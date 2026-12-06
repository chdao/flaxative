//! The default-avatar route (Desktop shell plan, Task 31; spec §11, #734 item 3):
//! `GET /avatars/default/<index>.png?token=…` serves the caller's bundled images under the
//! same token and origin rules as `/status`.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use flaxative_status_api::{AppInfo, StatusApi, StatusApiConfig};
use secrecy::SecretString;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::timeout;

const TOKEN: &str = "avatar-token-0123456789abcdef";
/// A hang bound for what a test expects, generous for a loaded or parallel CI runner.
const WAIT: Duration = Duration::from_secs(30);

/// Stand-ins for the bundled PNGs: distinct bytes per index, one of them not UTF-8.
fn images() -> Arc<[Bytes]> {
    vec![
        Bytes::from_static(b"\x89PNG\r\n\x1a\nzero"),
        Bytes::from_static(b"\x89PNG\r\n\x1a\none\xff\x00"),
        Bytes::from_static(b"\x89PNG\r\n\x1a\ntwo"),
    ]
    .into()
}

fn start(enabled: bool) -> (StatusApi, Option<SocketAddr>) {
    let api = StatusApi::start(StatusApiConfig {
        enabled,
        token: SecretString::from(TOKEN),
        port: 0,
        app: AppInfo::stable("1.2.3"),
        control: false,
        default_avatars: images(),
    });
    let addr = api.local_addr();
    (api, addr)
}

struct HttpResponse {
    status: u16,
    head: String,
    body: Vec<u8>,
}

impl HttpResponse {
    fn header(&self, name: &str) -> Option<&str> {
        self.head.lines().skip(1).find_map(|line| {
            let (key, value) = line.split_once(':')?;
            key.trim().eq_ignore_ascii_case(name).then(|| value.trim())
        })
    }
}

async fn http(
    addr: SocketAddr,
    method: &str,
    target: &str,
    headers: &[(&str, &str)],
) -> HttpResponse {
    let mut stream = TcpStream::connect(addr).await.expect("connect");
    let mut request = format!("{method} {target} HTTP/1.1\r\nHost: {addr}\r\n");
    for (name, value) in headers {
        request.push_str(&format!("{name}: {value}\r\n"));
    }
    request.push_str("\r\n");
    stream
        .write_all(request.as_bytes())
        .await
        .expect("write request");
    let mut raw = Vec::new();
    timeout(WAIT, stream.read_to_end(&mut raw))
        .await
        .expect("response in time")
        .expect("read");
    let end = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .expect("complete response head");
    let head = String::from_utf8(raw[..end].to_vec()).expect("utf-8 head");
    let body = raw[end + 4..].to_vec();
    let status = head
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse().ok())
        .expect("status code in status line");
    HttpResponse { status, head, body }
}

async fn get(addr: SocketAddr, target: &str, headers: &[(&str, &str)]) -> HttpResponse {
    http(addr, "GET", target, headers).await
}

fn avatar_path(index: &str) -> String {
    format!("/avatars/default/{index}.png?token={TOKEN}")
}

#[tokio::test]
async fn default_avatar_served_with_token_only() {
    let (_api, addr) = start(true);
    let addr = addr.expect("listening");

    for (index, image) in images().iter().enumerate() {
        let response = get(addr, &avatar_path(&index.to_string()), &[]).await;
        assert_eq!(response.status, 200, "{}", response.head);
        assert_eq!(response.header("content-type"), Some("image/png"));
        assert_eq!(response.header("cache-control"), Some("max-age=86400"));
        assert_eq!(
            response.header("content-length"),
            Some(image.len().to_string().as_str())
        );
        assert_eq!(response.body, image.as_ref());
    }

    // No token, a wrong one, an empty one: refused, and no image bytes leak.
    for target in [
        "/avatars/default/0.png".to_owned(),
        "/avatars/default/0.png?token=wrong".to_owned(),
        "/avatars/default/0.png?token=".to_owned(),
        format!("/avatars/default/0.png?token={TOKEN}x"),
    ] {
        let response = get(addr, &target, &[]).await;
        assert_eq!(response.status, 403, "{target}");
        assert!(response.body.is_empty(), "{target}");
    }

    // Unknown index (and anything that is not a plain index): 404, but only with the token.
    for index in [
        "3", "255", "256", "-1", "01", "+1", "x", "", "0.png", "1%20",
    ] {
        let response = get(addr, &avatar_path(index), &[]).await;
        assert_eq!(response.status, 404, "index {index:?}");
        assert!(response.body.is_empty());
    }
    let response = get(addr, "/avatars/default/9.png", &[]).await;
    assert_eq!(
        response.status, 403,
        "an unknown index is not revealed without the token"
    );
    for target in [
        format!("/avatars/default/0.jpg?token={TOKEN}"),
        format!("/avatars/default/0?token={TOKEN}"),
        format!("/avatars/0.png?token={TOKEN}"),
        format!("/avatars/default/a/0.png?token={TOKEN}"),
        format!("/avatars/default/?token={TOKEN}"),
    ] {
        assert_eq!(get(addr, &target, &[]).await.status, 404, "{target}");
    }

    // Read-only: other methods are refused as on `/status`.
    let response = http(addr, "POST", &avatar_path("0"), &[]).await;
    assert_eq!(response.status, 405);
    assert_eq!(response.header("allow"), Some("GET"));

    // `/status` still answers.
    let status = get(addr, &format!("/status?token={TOKEN}"), &[]).await;
    assert_eq!(status.status, 200);
    assert_eq!(status.header("cache-control"), Some("no-store"));
}

#[tokio::test]
async fn web_origin_refused_for_avatars() {
    let (_api, addr) = start(true);
    let addr = addr.expect("listening");
    let target = avatar_path("1");
    for origin in ["https://example.com", "http://localhost.example.com"] {
        let response = get(addr, &target, &[("Origin", origin)]).await;
        assert_eq!(response.status, 403, "{origin}");
        assert!(response.body.is_empty());
    }
    for origin in ["null", "http://localhost:3000", "app://companion"] {
        let response = get(addr, &target, &[("Origin", origin)]).await;
        assert_eq!(response.status, 200, "{origin}");
    }
}

#[tokio::test]
async fn avatars_follow_the_enabled_switch() {
    let (api, addr) = start(false);
    assert_eq!(addr, None, "disabled: nothing listens");
    api.set_enabled(true);
    let addr = api.local_addr().expect("listening");
    assert_eq!(get(addr, &avatar_path("2"), &[]).await.status, 200);

    // A rotated token takes effect for images too.
    api.set_token(SecretString::from("rotated-token"));
    assert_eq!(get(addr, &avatar_path("2"), &[]).await.status, 403);
    let rotated = get(addr, "/avatars/default/2.png?token=rotated-token", &[]).await;
    assert_eq!(rotated.status, 200);
}

#[tokio::test]
async fn no_images_means_every_index_is_unknown() {
    let mut config = StatusApiConfig::new(true, SecretString::from(TOKEN), AppInfo::stable("1"));
    assert!(
        config.default_avatars.is_empty(),
        "`new` hands in no images"
    );
    assert!(!config.control, "control is off by default");
    config.port = 0;
    let api = StatusApi::start(config);
    let addr = api.local_addr().expect("listening");
    assert_eq!(get(addr, &avatar_path("0"), &[]).await.status, 404);
}
