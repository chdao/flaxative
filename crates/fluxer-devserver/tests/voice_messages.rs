//! Voice messages on the devserver (voice messages plan, Task 4): the `.m4a` and `.aac`
//! types, `duration` and `waveform` echoed on both upload paths, the server's rules for a
//! message with the `VOICE_MESSAGE` flag (`MessageValidationService.ts:230-293`,
//! `AttachmentProcessingService.ts:318-324`), the published limit and the flaky scenario.
//! Only loopback traffic; the "audio" bytes are a generated pattern.

use std::path::PathBuf;

use fluxer_api::ApiClient;
use fluxer_devserver::{DEMO_LOGIN, DEMO_PASSWORD, DevServer};
use fluxer_proto::models::{PresignResponse, UploadMode};
use fluxer_proto::{LoginRequest, LoginResponse, Message, Snowflake};
use reqwest::header::AUTHORIZATION;
use reqwest::{Method, StatusCode};
use secrecy::ExposeSecret;
use serde_json::{Value, json};
use uuid::Uuid;

const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
const VOICE_MESSAGE: u64 = 1 << 13;

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

struct Session {
    server: DevServer,
    http: reqwest::Client,
    token: String,
}

impl Session {
    async fn start(scenario: &str) -> Self {
        let server = DevServer::spawn(&fixtures(), scenario);
        let api = ApiClient::new(server.instance_url.clone(), Uuid::nil());
        let LoginResponse::Ok(session) = api
            .login(&LoginRequest {
                login: DEMO_LOGIN.to_owned(),
                password: DEMO_PASSWORD.to_owned(),
            })
            .await
            .unwrap()
        else {
            panic!("the demo login asked for MFA");
        };
        Self {
            server,
            http: reqwest::Client::new(),
            token: session.token,
        }
    }

    fn url(&self, path: &str) -> String {
        format!("{}api/v1{path}", self.server.instance_url)
    }

    async fn call(&self, method: Method, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        let mut request = self
            .http
            .request(method, self.url(path))
            .header(AUTHORIZATION, &self.token);
        if let Some(body) = body {
            request = request.json(&body);
        }
        let response = request.send().await.unwrap();
        let status = response.status();
        let bytes = response.bytes().await.unwrap();
        let body = if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes).unwrap()
        };
        (status, body)
    }

    async fn send_multipart(
        &self,
        payload: &Value,
        files: &[(&str, &str, &[u8])],
    ) -> (StatusCode, Value) {
        let boundary = "----flaxative-voice-boundary-3c9a";
        let mut body = Vec::new();
        body.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"payload_json\"\r\n\
                 Content-Type: application/json\r\n\r\n{payload}\r\n"
            )
            .as_bytes(),
        );
        for (index, (filename, content_type, bytes)) in files.iter().enumerate() {
            body.extend_from_slice(
                format!(
                    "--{boundary}\r\nContent-Disposition: form-data; name=\"files[{index}]\"; \
                     filename=\"{filename}\"\r\nContent-Type: {content_type}\r\n\r\n"
                )
                .as_bytes(),
            );
            body.extend_from_slice(bytes);
            body.extend_from_slice(b"\r\n");
        }
        body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
        let response = self
            .http
            .post(self.url(&format!("/channels/{GENERAL}/messages")))
            .header(AUTHORIZATION, &self.token)
            .header(
                reqwest::header::CONTENT_TYPE,
                format!("multipart/form-data; boundary={boundary}"),
            )
            .body(body)
            .send()
            .await
            .unwrap();
        let status = response.status();
        let bytes = response.bytes().await.unwrap();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    /// Presigns and `PUT`s one file; the `PUT`'s status and the upload's key.
    async fn presign_put(
        &self,
        filename: &str,
        content_type: &str,
        bytes: &[u8],
    ) -> (StatusCode, String) {
        let (status, body) = self
            .call(
                Method::POST,
                &format!("/channels/{GENERAL}/attachments"),
                Some(json!({"attachments": [
                    {"id": 0, "filename": filename, "file_size": bytes.len(), "content_type": content_type},
                ]})),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let presigned: PresignResponse = serde_json::from_value(body).unwrap();
        let item = &presigned.attachments[0];
        let UploadMode::Singlepart { upload_url } = &item.upload_mode else {
            panic!("a small file is a single-part upload");
        };
        let put = self
            .http
            .put(upload_url.expose_secret())
            .body(bytes.to_vec())
            .send()
            .await
            .unwrap();
        (put.status(), item.upload_filename.clone())
    }
}

/// Stand-in bytes for an `.m4a`: the devserver stores what it gets.
fn audio_bytes() -> Vec<u8> {
    (0..4096u32).map(|i| (i * 7 % 251) as u8).collect()
}

fn voice_payload(nonce: &str) -> Value {
    json!({
        "nonce": nonce,
        "flags": VOICE_MESSAGE,
        "attachments": [{
            "id": "0",
            "filename": "voice-message-1764806400000.m4a",
            "title": "voice-message-1764806400000.m4a",
            "flags": 0,
            "duration": 3,
            "waveform": "AAAA",
        }],
    })
}

fn field_code(body: &Value) -> (String, String, String) {
    (
        body["code"].as_str().unwrap_or_default().to_owned(),
        body["errors"][0]["path"]
            .as_str()
            .unwrap_or_default()
            .to_owned(),
        body["errors"][0]["code"]
            .as_str()
            .unwrap_or_default()
            .to_owned(),
    )
}

#[tokio::test]
async fn m4a_and_aac_types() {
    let session = Session::start("voice_messages").await;
    let bytes = audio_bytes();
    let (status, body) = session
        .send_multipart(
            &json!({"nonce": "types", "attachments": [
                {"id": "0", "filename": "a.m4a"}, {"id": "1", "filename": "b.aac"},
            ]}),
            &[
                ("a.m4a", "application/octet-stream", &bytes),
                ("b.aac", "application/octet-stream", &bytes),
            ],
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let sent: Message = serde_json::from_value(body).unwrap();
    let types: Vec<_> = sent
        .attachments
        .iter()
        .map(|a| a.content_type.clone().unwrap_or_default())
        .collect();
    assert_eq!(types, ["audio/mp4", "audio/aac"]);
}

#[tokio::test]
async fn duration_and_waveform_are_echoed() {
    // Multipart.
    let session = Session::start("voice_messages").await;
    let bytes = audio_bytes();
    let (status, body) = session
        .send_multipart(
            &voice_payload("multipart"),
            &[("voice-message-1764806400000.m4a", "audio/mp4", &bytes)],
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let sent: Message = serde_json::from_value(body).unwrap();
    assert_eq!(sent.flags & VOICE_MESSAGE, VOICE_MESSAGE);
    assert_eq!(sent.attachments[0].duration, Some(3.0));
    assert_eq!(sent.attachments[0].waveform.as_deref(), Some("AAAA"));
    assert_eq!(
        sent.attachments[0].content_type.as_deref(),
        Some("audio/mp4")
    );

    // Presigned.
    let session = Session::start("voice_messages_presigned").await;
    let (put, key) = session
        .presign_put("voice-message-1764806400000.m4a", "audio/mp4", &bytes)
        .await;
    assert_eq!(put, StatusCode::OK);
    let mut payload = voice_payload("presigned");
    payload["attachments"][0]["upload_filename"] = json!(key);
    payload["attachments"][0]["file_size"] = json!(bytes.len());
    payload["attachments"][0]["content_type"] = json!("audio/mp4");
    let (status, body) = session
        .call(
            Method::POST,
            &format!("/channels/{GENERAL}/messages"),
            Some(payload),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let sent: Message = serde_json::from_value(body).unwrap();
    assert_eq!(sent.attachments[0].duration, Some(3.0));
    assert_eq!(sent.attachments[0].waveform.as_deref(), Some("AAAA"));
    assert_eq!(
        sent.attachments[0].content_type.as_deref(),
        Some("audio/mp4")
    );
}

#[tokio::test]
async fn voice_rules_match_the_server() {
    let session = Session::start("voice_messages_limit").await;
    let bytes = audio_bytes();
    let file = [(
        "voice-message-1764806400000.m4a",
        "audio/mp4",
        bytes.as_slice(),
    )];

    let refused = |payload: Value, files: Vec<(&'static str, &'static str, Vec<u8>)>| {
        let session = &session;
        async move {
            let files: Vec<(&str, &str, &[u8])> = files
                .iter()
                .map(|(name, kind, bytes)| (*name, *kind, bytes.as_slice()))
                .collect();
            let (status, body) = session.send_multipart(&payload, &files).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
            field_code(&body)
        }
    };
    let one = || {
        vec![(
            "voice-message-1764806400000.m4a",
            "audio/mp4",
            audio_bytes(),
        )]
    };

    let mut payload = voice_payload("content");
    payload["content"] = json!("hello");
    assert_eq!(
        refused(payload, one()).await,
        (
            "INVALID_FORM_BODY".into(),
            "content".into(),
            "VOICE_MESSAGES_CANNOT_HAVE_CONTENT".into()
        )
    );

    let mut payload = voice_payload("two");
    payload["attachments"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": "1", "filename": "b.m4a", "duration": 1, "waveform": "AA=="}));
    let mut two = one();
    two.push(("b.m4a", "audio/mp4", audio_bytes()));
    assert_eq!(
        refused(payload, two).await.2,
        "VOICE_MESSAGES_REQUIRE_SINGLE_ATTACHMENT"
    );

    let mut payload = voice_payload("no-waveform");
    payload["attachments"][0]
        .as_object_mut()
        .unwrap()
        .remove("waveform");
    assert_eq!(
        refused(payload, one()).await,
        (
            "INVALID_FORM_BODY".into(),
            "attachments.0.waveform".into(),
            "VOICE_MESSAGES_ATTACHMENT_WAVEFORM_REQUIRED".into()
        )
    );

    let mut payload = voice_payload("no-duration");
    payload["attachments"][0]
        .as_object_mut()
        .unwrap()
        .remove("duration");
    assert_eq!(
        refused(payload, one()).await,
        (
            "INVALID_FORM_BODY".into(),
            "attachments.0.duration".into(),
            "VOICE_MESSAGES_ATTACHMENT_DURATION_REQUIRED".into()
        )
    );

    // Over the scenario's limit of 2 s.
    let (status, body) = session.send_multipart(&voice_payload("long"), &file).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(
        field_code(&body),
        (
            "INVALID_FORM_BODY".into(),
            "attachments.0.duration".into(),
            "VOICE_MESSAGES_DURATION_EXCEEDS_LIMIT".into()
        )
    );
    assert_eq!(
        body["errors"][0]["message"],
        "Voice message duration can't exceed 2 seconds."
    );

    let mut payload = voice_payload("text");
    payload["attachments"][0]["filename"] = json!("notes.txt");
    payload["attachments"][0]["duration"] = json!(1);
    let text = vec![("notes.txt", "text/plain", b"hello".to_vec())];
    assert_eq!(
        refused(payload, text).await,
        (
            "INVALID_FORM_BODY".into(),
            "attachments.0.upload_filename".into(),
            "VOICE_MESSAGES_ATTACHMENT_MUST_BE_AUDIO".into()
        )
    );

    // A valid one: within the limit.
    let mut payload = voice_payload("ok");
    payload["attachments"][0]["duration"] = json!(2);
    let (status, body) = session.send_multipart(&payload, &file).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let sent: Message = serde_json::from_value(body).unwrap();
    assert_eq!(sent.flags & VOICE_MESSAGE, VOICE_MESSAGE);
}

#[tokio::test]
async fn limit_is_published() {
    let session = Session::start("voice_messages_limit").await;
    let (_, well_known) = session
        .call(Method::GET, "/../.well-known/fluxer", None)
        .await;
    let default = well_known["limits"]["rules"]
        .as_array()
        .unwrap()
        .iter()
        .find(|rule| rule["id"] == "default")
        .expect("the default rule");
    assert_eq!(default["overrides"]["max_voice_message_duration"], 2);
}

#[tokio::test]
async fn flaky_refuses_the_first_uploads() {
    let session = Session::start("voice_messages_flaky").await;
    let bytes = audio_bytes();
    let file = [(
        "voice-message-1764806400000.m4a",
        "audio/mp4",
        bytes.as_slice(),
    )];
    // Multipart: the first four sends are refused, the fifth goes through.
    for attempt in 0..4 {
        let (status, _) = session
            .send_multipart(&voice_payload(&format!("refused-{attempt}")), &file)
            .await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "send {attempt}");
    }
    let (status, body) = session
        .send_multipart(&voice_payload("through"), &file)
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // Presigned: the first four `PUT`s are refused, the next one goes through.
    for attempt in 0..4 {
        let (put, _) = session
            .presign_put(&format!("voice-message-{attempt}.m4a"), "audio/mp4", &bytes)
            .await;
        assert_eq!(put, StatusCode::SERVICE_UNAVAILABLE, "PUT {attempt}");
    }
    let (put, _) = session
        .presign_put("voice-message-9.m4a", "audio/mp4", &bytes)
        .await;
    assert_eq!(put, StatusCode::OK);
}

#[tokio::test]
async fn slowmode_scenario_sets_the_rate() {
    let session = Session::start("voice_messages_slowmode").await;
    let (status, channel) = session
        .call(Method::GET, &format!("/channels/{GENERAL}"), None)
        .await;
    assert_eq!(status, StatusCode::OK, "{channel}");
    assert_eq!(channel["rate_limit_per_user"], 60);
}
