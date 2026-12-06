//! The media route's byte ranges and the video fixtures of the `textchat` scenario (Text
//! chat 68). Ranges are answered as the media proxy answers them
//! (`fluxer_media_proxy/src/server/response/mod.rs` `media_response`, `src/http_headers.rs`,
//! `fluxer_common/src/http_range.rs`): `206` with `Content-Range: bytes a-b/size`, `416` with
//! `bytes */size`, `Accept-Ranges: bytes` on both; an expired attachment signature is the
//! proxy's `404` (`server/attachment_signature.rs`). Nothing leaves the loopback interface.

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use fluxer_api::ApiClient;
use fluxer_devserver::{DEMO_LOGIN, DEMO_PASSWORD, DevServer};
use fluxer_proto::{EmbedType, LoginRequest, LoginResponse, Message, Snowflake};
use reqwest::StatusCode;
use reqwest::header::{ACCEPT_RANGES, AUTHORIZATION, CONTENT_RANGE, CONTENT_TYPE, RANGE};
use serde_json::{Value, json};
use uuid::Uuid;

const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
/// The video attachment of `fixtures/textchat/history.json` (`composer.mp4`).
const VIDEO_ATTACHMENT: Snowflake = Snowflake(1_554_253_267_360_284_672);

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(fixtures().join("media").join(name)).expect("the video fixture")
}

struct Rig {
    server: DevServer,
    http: reqwest::Client,
}

impl Rig {
    fn start() -> Self {
        Self {
            server: DevServer::spawn(&fixtures(), "textchat"),
            http: reqwest::Client::new(),
        }
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.server.instance_url)
    }

    fn clip_url(&self) -> String {
        self.url(&format!(
            "media/attachments/{GENERAL}/{VIDEO_ATTACHMENT}/composer.mp4"
        ))
    }

    async fn get(&self, url: &str, range: Option<&str>) -> reqwest::Response {
        let mut request = self.http.get(url);
        if let Some(range) = range {
            request = request.header(RANGE, range);
        }
        request.send().await.unwrap()
    }

    async fn token(&self) -> String {
        let api = ApiClient::new(self.server.instance_url.clone(), Uuid::nil());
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
        session.token
    }
}

fn header(response: &reqwest::Response, name: reqwest::header::HeaderName) -> Option<String> {
    response
        .headers()
        .get(name)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned)
}

#[tokio::test]
async fn media_ranges_answer_206_with_content_range() {
    let rig = Rig::start();
    let clip = fixture("clip_h264_aac.mp4");
    let len = clip.len();

    let whole = rig.get(&rig.clip_url(), None).await;
    assert_eq!(whole.status(), StatusCode::OK);
    assert_eq!(header(&whole, ACCEPT_RANGES).as_deref(), Some("bytes"));
    assert_eq!(header(&whole, CONTENT_TYPE).as_deref(), Some("video/mp4"));
    assert_eq!(whole.bytes().await.unwrap().to_vec(), clip);

    let cases = [
        ("bytes=0-99", 0, 99),
        ("bytes=100-", 100, len - 1),
        ("bytes=-10", len - 10, len - 1),
        // An end past the file is cut to it.
        ("bytes=50-99999999", 50, len - 1),
    ];
    for (range, start, end) in cases {
        let response = rig.get(&rig.clip_url(), Some(range)).await;
        assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT, "{range}");
        assert_eq!(header(&response, ACCEPT_RANGES).as_deref(), Some("bytes"));
        assert_eq!(
            header(&response, CONTENT_RANGE),
            Some(format!("bytes {start}-{end}/{len}")),
            "{range}"
        );
        assert_eq!(
            response.bytes().await.unwrap().to_vec(),
            clip[start..=end],
            "{range}"
        );
    }

    // The GIFV embed's video, proxied under `external/`.
    let gifv = fixture("gifv_h264.mp4");
    let response = rig
        .get(&rig.url("media/external/party.mp4"), Some("bytes=0-15"))
        .await;
    assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(
        header(&response, CONTENT_RANGE),
        Some(format!("bytes 0-15/{}", gifv.len()))
    );
    assert_eq!(response.bytes().await.unwrap().to_vec(), gifv[..16]);
}

#[tokio::test]
async fn bad_range_is_416() {
    let rig = Rig::start();
    let len = fixture("clip_h264_aac.mp4").len();
    for range in [
        format!("bytes={len}-"),
        format!("bytes={}-{}", len + 10, len + 20),
        "bytes=20-10".to_owned(),
        "bytes=-0".to_owned(),
    ] {
        let response = rig.get(&rig.clip_url(), Some(&range)).await;
        assert_eq!(
            response.status(),
            StatusCode::RANGE_NOT_SATISFIABLE,
            "{range}"
        );
        assert_eq!(
            header(&response, CONTENT_RANGE),
            Some(format!("bytes */{len}")),
            "{range}"
        );
        assert_eq!(header(&response, ACCEPT_RANGES).as_deref(), Some("bytes"));
    }
    // A range that does not parse is ignored: the whole file (RFC 9110 §14.2).
    for range in ["bytes=abc-", "items=0-10", "bytes=0-1,5-6"] {
        let response = rig.get(&rig.clip_url(), Some(range)).await;
        assert_eq!(response.status(), StatusCode::OK, "{range}");
        assert_eq!(response.bytes().await.unwrap().len(), len, "{range}");
    }
}

#[tokio::test]
async fn scenario_has_video_and_gifv_messages() {
    let rig = Rig::start();
    let token = rig.token().await;
    let messages: Vec<Message> = rig
        .http
        .get(rig.url(&format!("api/v1/channels/{GENERAL}/messages?limit=100")))
        .header(AUTHORIZATION, &token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();

    let video = messages
        .iter()
        .flat_map(|message| &message.attachments)
        .find(|attachment| attachment.content_type.as_deref() == Some("video/mp4"))
        .expect("a message with an MP4 attachment");
    assert!(video.width.is_some() && video.height.is_some());
    assert!(video.placeholder.is_some());
    assert!(video.duration.is_some());
    let proxy_url = video.proxy_url.clone();

    let gifv = messages
        .iter()
        .flat_map(|message| &message.embeds)
        .find(|embed| embed.r#type == EmbedType::Gifv)
        .expect("a message with a GIFV embed");
    let gifv_url = gifv
        .video
        .as_ref()
        .and_then(|video| video.proxy_url.clone())
        .expect("the GIFV's proxied video");

    for (url, fixture_name) in [
        (proxy_url, "clip_h264_aac.mp4"),
        (gifv_url, "gifv_h264.mp4"),
    ] {
        let response = rig.get(&url, None).await;
        assert_eq!(response.status(), StatusCode::OK, "{url}");
        let bytes = response.bytes().await.unwrap();
        assert_eq!(&bytes[4..8], b"ftyp", "an MP4: {url}");
        assert_eq!(bytes.to_vec(), fixture(fixture_name));
    }
}

#[tokio::test]
async fn expired_signed_url_is_404_until_refreshed() {
    let rig = Rig::start();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let expired = format!(
        "{}?ex={:08x}&is={:08x}&hm=0bad",
        rig.clip_url(),
        now - 60,
        now - 86_460
    );
    let response = rig.get(&expired, Some("bytes=0-99")).await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);

    let valid = format!(
        "{}?ex={:08x}&is={:08x}&hm=0bad",
        rig.clip_url(),
        now + 600,
        now
    );
    let response = rig.get(&valid, Some("bytes=0-99")).await;
    assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);

    // `POST /attachments/refresh-urls` re-signs it with a fresh `ex`.
    let token = rig.token().await;
    let answer: Value = rig
        .http
        .post(rig.url("api/v1/attachments/refresh-urls"))
        .header(AUTHORIZATION, &token)
        .json(&json!({"attachment_urls": [expired]}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let refreshed = answer["refreshed_urls"][0]["refreshed"]
        .as_str()
        .expect("a refreshed URL")
        .to_owned();
    assert_eq!(answer["refreshed_urls"][0]["original"], json!(expired));
    assert_ne!(refreshed, expired);
    let response = rig.get(&refreshed, Some("bytes=0-99")).await;
    assert_eq!(
        response.status(),
        StatusCode::PARTIAL_CONTENT,
        "{refreshed}"
    );

    // A URL that is not one of the instance's attachments comes back as it is.
    let foreign = "https://elsewhere.example/a.mp4?ex=00000001";
    let answer: Value = rig
        .http
        .post(rig.url("api/v1/attachments/refresh-urls"))
        .header(AUTHORIZATION, &token)
        .json(&json!({"attachment_urls": [foreign]}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(answer["refreshed_urls"][0]["refreshed"], json!(foreign));
}
