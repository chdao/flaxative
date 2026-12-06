//! End-to-end tests of the companion status server over real loopback sockets.
//!
//! Each test starts its own server on an ephemeral port (`port: 0`) and talks to it with a
//! hand-rolled HTTP/1.1 client and the `tokio-tungstenite` WebSocket client.

use std::net::SocketAddr;
use std::time::Duration;

use flaxative_status_api::{
    AppInfo, MAX_CLIENTS, StatusApi, StatusApiConfig, VoiceStatusChannel,
    VoiceStatusConnectionState, VoiceStatusParticipant, VoiceStatusPayload,
};
use futures_util::{SinkExt, StreamExt};
use secrecy::SecretString;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::{self, Message};
use tokio_tungstenite::{WebSocketStream, client_async};

const TOKEN: &str = "test-token-0123456789abcdef";
/// A hang bound for what a test expects, generous for a loaded or parallel CI runner.
const WAIT: Duration = Duration::from_secs(30);

type Ws = WebSocketStream<TcpStream>;

fn app() -> AppInfo {
    AppInfo {
        version: "1.2.3".to_owned(),
        channel: "stable".to_owned(),
        platform: "linux".to_owned(),
    }
}

fn config(enabled: bool) -> StatusApiConfig {
    StatusApiConfig {
        enabled,
        token: SecretString::from(TOKEN),
        port: 0,
        app: app(),
        control: false,
        default_avatars: std::sync::Arc::from([]),
    }
}

fn start(enabled: bool) -> (StatusApi, SocketAddr) {
    let api = StatusApi::start(config(enabled));
    let addr = api.local_addr().expect("server is listening");
    assert!(
        addr.ip().is_loopback(),
        "must bind loopback only, got {addr}"
    );
    (api, addr)
}

fn hello() -> Value {
    json!({
        "type": "hello",
        "version": 1,
        "app": {"version": "1.2.3", "channel": "stable", "platform": "linux"},
    })
}

fn hello_with(voice_status: Value) -> Value {
    let mut value = hello();
    value["voice_status"] = voice_status;
    value
}

struct HttpResponse {
    status: u16,
    head: String,
    body: String,
}

impl HttpResponse {
    fn header(&self, name: &str) -> Option<&str> {
        self.head.lines().skip(1).find_map(|line| {
            let (key, value) = line.split_once(':')?;
            key.trim().eq_ignore_ascii_case(name).then(|| value.trim())
        })
    }

    fn json(&self) -> Value {
        serde_json::from_str(&self.body).expect("body is JSON")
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
    let text = String::from_utf8(raw).expect("utf-8 response");
    let (head, body) = text.split_once("\r\n\r\n").expect("complete response head");
    let status = head
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse().ok())
        .expect("status code in status line");
    HttpResponse {
        status,
        head: head.to_owned(),
        body: body.to_owned(),
    }
}

async fn get(addr: SocketAddr, target: &str, headers: &[(&str, &str)]) -> HttpResponse {
    http(addr, "GET", target, headers).await
}

fn status_path() -> String {
    format!("/status?token={TOKEN}")
}

async fn try_ws(addr: SocketAddr, token: &str) -> Result<Ws, tungstenite::Error> {
    let stream = TcpStream::connect(addr).await.expect("connect");
    let url = format!("ws://{addr}/status?token={token}");
    client_async(url, stream).await.map(|(ws, _response)| ws)
}

async fn ws(addr: SocketAddr) -> Ws {
    try_ws(addr, TOKEN).await.expect("websocket handshake")
}

/// Next JSON text message; control frames are skipped.
async fn next_json(ws: &mut Ws) -> Value {
    loop {
        let message = timeout(WAIT, ws.next())
            .await
            .expect("message in time")
            .expect("stream still open")
            .expect("valid frame");
        match message {
            Message::Text(text) => return serde_json::from_str(text.as_str()).expect("JSON text"),
            Message::Ping(_) | Message::Pong(_) => {}
            other => panic!("unexpected message: {other:?}"),
        }
    }
}

/// Connects and consumes the two greeting messages.
async fn ws_greeted(addr: SocketAddr) -> Ws {
    let mut ws = ws(addr).await;
    assert_eq!(next_json(&mut ws).await, hello());
    assert_eq!(next_json(&mut ws).await["type"], "voice_status");
    ws
}

/// Asserts the server ended the connection (close frame, EOF or reset) without more data.
async fn assert_closed(ws: &mut Ws) {
    loop {
        match timeout(WAIT, ws.next()).await.expect("close in time") {
            None | Some(Err(_)) | Some(Ok(Message::Close(_))) => return,
            Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
            Some(Ok(other)) => panic!("expected close, got {other:?}"),
        }
    }
}

fn payload(speaking: bool) -> VoiceStatusPayload {
    VoiceStatusPayload {
        connection_state: VoiceStatusConnectionState::Connected,
        connected: true,
        self_user_id: Some("1001".to_owned()),
        presence_status: Some("online".to_owned()),
        self_mute: false,
        self_deaf: false,
        self_video: false,
        self_stream: false,
        channel: Some(VoiceStatusChannel {
            guild_id: Some("2002".to_owned()),
            guild_name: Some("Guild".to_owned()),
            channel_id: "3003".to_owned(),
            channel_name: Some("General".to_owned()),
            participants: vec![VoiceStatusParticipant {
                user_id: "1001".to_owned(),
                username: "charles".to_owned(),
                display_name: "Charles".to_owned(),
                avatar_url: None,
                is_self: true,
                speaking,
                self_mute: false,
                self_deaf: false,
                server_mute: false,
                server_deaf: false,
                camera_on: false,
                streaming: false,
            }],
        }),
        game: None,
    }
}

fn payload_json(speaking: bool) -> Value {
    json!({
        "connectionState": "connected",
        "connected": true,
        "selfUserId": "1001",
        "presenceStatus": "online",
        "selfMute": false,
        "selfDeaf": false,
        "selfVideo": false,
        "selfStream": false,
        "channel": {
            "guildId": "2002",
            "guildName": "Guild",
            "channelId": "3003",
            "channelName": "General",
            "participants": [{
                "userId": "1001",
                "username": "charles",
                "displayName": "Charles",
                "avatarUrl": null,
                "isSelf": true,
                "speaking": speaking,
                "selfMute": false,
                "selfDeaf": false,
                "serverMute": false,
                "serverDeaf": false,
                "cameraOn": false,
                "streaming": false,
            }],
        },
    })
}

#[tokio::test]
async fn get_hello_with_valid_token() {
    let (_api, addr) = start(true);
    let response = get(addr, &status_path(), &[]).await;
    assert_eq!(response.status, 200);
    assert_eq!(response.header("cache-control"), Some("no-store"));
    assert_eq!(response.header("content-type"), Some("application/json"));
    assert_eq!(response.json(), hello_with(Value::Null));
}

#[tokio::test]
async fn wrong_token_403() {
    let (_api, addr) = start(true);
    for target in [
        "/status?token=wrong".to_owned(),
        "/status".to_owned(),
        "/status?token=".to_owned(),
        format!("/status?token={TOKEN}x"),
        format!("/status?other={TOKEN}"),
    ] {
        let response = get(addr, &target, &[]).await;
        assert_eq!(response.status, 403, "{target}");
        assert!(response.body.is_empty(), "{target} leaked a body");
    }
    match try_ws(addr, "wrong").await {
        Err(tungstenite::Error::Http(response)) => assert_eq!(response.status(), 403),
        other => panic!("expected HTTP 403, got {other:?}"),
    }
}

#[tokio::test]
async fn web_origin_403_localhost_ok() {
    let (_api, addr) = start(true);
    let path = status_path();
    for origin in [
        "https://example.com",
        "http://example.com:21863",
        "http://localhost.example.com",
        "https://127.0.0.1.example.com",
        "http://user@example.com",
        "http://localhost@example.com",
        "not a url",
    ] {
        let response = get(addr, &path, &[("Origin", origin)]).await;
        assert_eq!(response.status, 403, "origin {origin:?} must be refused");
        assert!(response.body.is_empty());
    }
    for origin in [
        "null",
        "http://localhost",
        "http://localhost:3000",
        "https://LOCALHOST:8443",
        "http://127.0.0.1:5173",
        "http://[::1]:8080",
        "app://fluxer",
        "file://",
        "streamdeck://plugin",
    ] {
        let response = get(addr, &path, &[("Origin", origin)]).await;
        assert_eq!(response.status, 200, "origin {origin:?} must be allowed");
    }

    // The same rule guards the WebSocket upgrade.
    let stream = TcpStream::connect(addr).await.expect("connect");
    let request = tungstenite::http::Request::builder()
        .uri(format!("ws://{addr}{path}"))
        .header("Host", addr.to_string())
        .header("Origin", "https://example.com")
        .header("Connection", "Upgrade")
        .header("Upgrade", "websocket")
        .header("Sec-WebSocket-Version", "13")
        .header(
            "Sec-WebSocket-Key",
            tungstenite::handshake::client::generate_key(),
        )
        .body(())
        .expect("request");
    match client_async(request, stream).await {
        Err(tungstenite::Error::Http(response)) => assert_eq!(response.status(), 403),
        other => panic!("expected HTTP 403, got {other:?}"),
    }
}

#[tokio::test]
async fn disabled_does_not_listen() {
    // As in the Electron app, the port is only held while the API is enabled, so a disabled
    // client never keeps another one (or the Electron app) from serving it.
    let api = StatusApi::start(config(false));
    assert_eq!(api.local_addr(), None);
}

#[tokio::test]
async fn set_enabled_opens_and_closes_the_listener() {
    let (api, addr) = start(true);
    let mut ws = ws_greeted(addr).await;

    api.set_enabled(false);
    assert_closed(&mut ws).await;
    assert_eq!(api.local_addr(), None);
    let mut refused = false;
    // Polled for up to 30 s: generous for a loaded or parallel CI runner.
    for _ in 0..1500 {
        if TcpStream::connect(addr).await.is_err() {
            refused = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(refused, "listener still accepting after disabling");

    api.set_enabled(true);
    let addr = api.local_addr().expect("listening again");
    assert_eq!(get(addr, &status_path(), &[]).await.status, 200);
}

#[tokio::test]
async fn non_get_405() {
    let (_api, addr) = start(true);
    for method in ["POST", "PUT", "DELETE", "HEAD"] {
        let response = http(addr, method, &status_path(), &[("Content-Length", "0")]).await;
        assert_eq!(response.status, 405, "{method}");
        assert_eq!(response.header("allow"), Some("GET"), "{method}");
    }
    // Authorization is checked before the method, as in the Electron app.
    let response = http(
        addr,
        "POST",
        "/status?token=wrong",
        &[("Content-Length", "0")],
    )
    .await;
    assert_eq!(response.status, 403);
}

#[tokio::test]
async fn other_paths_404() {
    let (_api, addr) = start(true);
    for target in [
        "/",
        "/status/",
        "/statuses",
        &format!("/other?token={TOKEN}"),
    ] {
        let response = get(addr, target, &[]).await;
        assert_eq!(response.status, 404, "{target}");
    }
}

#[tokio::test]
async fn malformed_request_does_not_kill_the_server() {
    let (_api, addr) = start(true);
    let mut stream = TcpStream::connect(addr).await.expect("connect");
    stream
        .write_all(b"\x00\xff garbage\r\n\r\n")
        .await
        .expect("write");
    let mut raw = Vec::new();
    timeout(WAIT, stream.read_to_end(&mut raw))
        .await
        .expect("in time")
        .expect("read");
    assert!(
        raw.starts_with(b"HTTP/1.1 400 "),
        "{:?}",
        String::from_utf8_lossy(&raw)
    );
    assert_eq!(get(addr, &status_path(), &[]).await.status, 200);
}

#[tokio::test]
async fn ws_sends_hello_then_voice_status_null() {
    let (_api, addr) = start(true);
    let mut ws = ws(addr).await;
    assert_eq!(next_json(&mut ws).await, hello());
    assert_eq!(
        next_json(&mut ws).await,
        json!({"type": "voice_status", "data": null})
    );
}

#[tokio::test]
async fn ws_get_voice_status_op_replies() {
    let (api, addr) = start(true);
    let mut ws = ws_greeted(addr).await;

    ws.send(Message::text(r#"{"op":"get_voice_status"}"#))
        .await
        .expect("send");
    assert_eq!(
        next_json(&mut ws).await,
        json!({"type": "voice_status", "data": null})
    );

    // Junk and unknown ops are ignored without dropping the client.
    ws.send(Message::text("not json")).await.expect("send");
    ws.send(Message::text("[1,2]")).await.expect("send");
    ws.send(Message::text(r#"{"op":"nope"}"#))
        .await
        .expect("send");
    ws.send(Message::text(r#"{"op":7}"#)).await.expect("send");

    api.publish(Some(payload(false)));
    assert_eq!(
        next_json(&mut ws).await,
        json!({"type": "voice_status", "data": payload_json(false)})
    );
    ws.send(Message::text(r#"{"op":"get_voice_status"}"#))
        .await
        .expect("send");
    assert_eq!(
        next_json(&mut ws).await,
        json!({"type": "voice_status", "data": payload_json(false)})
    );
}

#[tokio::test]
async fn publish_only_pushes_on_change() {
    let (api, addr) = start(true);
    let mut ws = ws_greeted(addr).await;

    api.publish(None); // unchanged from the initial `null`: no push
    api.publish(Some(payload(false)));
    api.publish(Some(payload(false))); // unchanged: no push
    api.publish(Some(payload(true)));
    api.publish(Some(payload(true))); // unchanged: no push
    api.publish(None);

    for expected in [payload_json(false), payload_json(true), Value::Null] {
        assert_eq!(
            next_json(&mut ws).await,
            json!({"type": "voice_status", "data": expected})
        );
    }

    // Nothing else was queued in between: the next message is the next real change.
    api.publish(Some(payload(true)));
    assert_eq!(
        next_json(&mut ws).await,
        json!({"type": "voice_status", "data": payload_json(true)})
    );

    // One-shot readers and late joiners see the latest status.
    let response = get(addr, &status_path(), &[]).await;
    assert_eq!(response.json(), hello_with(payload_json(true)));
    let mut late = self::ws(addr).await;
    assert_eq!(next_json(&mut late).await, hello());
    assert_eq!(
        next_json(&mut late).await,
        json!({"type": "voice_status", "data": payload_json(true)})
    );
}

/// A speaking change (#732) reaches a connected client as soon as it is published, with no
/// throttle in between (the original pushes every change at once), and the one-shot GET
/// shows the current value.
#[tokio::test]
async fn speaking_change_is_pushed_at_once_and_shown_on_get() {
    let (api, addr) = start(true);
    api.publish(Some(payload(false)));
    let mut ws = ws(addr).await;
    assert_eq!(next_json(&mut ws).await, hello());
    assert_eq!(next_json(&mut ws).await["data"], payload_json(false));

    let mut slowest = Duration::ZERO;
    for round in 0..20 {
        let speaking = round % 2 == 0;
        let published = std::time::Instant::now();
        api.publish(Some(payload(speaking)));
        let message = next_json(&mut ws).await;
        slowest = slowest.max(published.elapsed());
        assert_eq!(
            message,
            json!({"type": "voice_status", "data": payload_json(speaking)})
        );
        let response = get(addr, &status_path(), &[]).await;
        assert_eq!(response.json(), hello_with(payload_json(speaking)));
    }
    println!("slowest speaking push: {slowest:?}");
    assert!(
        slowest < Duration::from_millis(100),
        "a speaking change took {slowest:?} to reach the client"
    );
}

// The plan names this test `17th_client_gets_503`; identifiers cannot start with a digit.
#[tokio::test]
async fn seventeenth_client_gets_503() {
    let (_api, addr) = start(true);
    assert_eq!(MAX_CLIENTS, 16);
    let mut clients = Vec::new();
    for _ in 0..MAX_CLIENTS {
        clients.push(ws_greeted(addr).await);
    }
    match try_ws(addr, TOKEN).await {
        Err(tungstenite::Error::Http(response)) => assert_eq!(response.status(), 503),
        other => panic!("expected HTTP 503, got {other:?}"),
    }
    // One-shot GET is not a client slot.
    assert_eq!(get(addr, &status_path(), &[]).await.status, 200);

    // A slot frees up when a client leaves.
    let mut leaving = clients.pop().expect("a client");
    leaving.close(None).await.expect("close");
    assert_closed(&mut leaving).await;
    let mut replacement = None;
    // Polled for up to 30 s: generous for a loaded or parallel CI runner.
    for _ in 0..1500 {
        match try_ws(addr, TOKEN).await {
            Ok(ws) => {
                replacement = Some(ws);
                break;
            }
            Err(_) => tokio::time::sleep(Duration::from_millis(20)).await,
        }
    }
    let mut replacement = replacement.expect("slot was released");
    assert_eq!(next_json(&mut replacement).await, hello());
}

#[tokio::test]
async fn set_token_disconnects_clients_and_rejects_the_old_token() {
    let (api, addr) = start(true);
    let mut ws = ws_greeted(addr).await;

    api.set_token(SecretString::from("rotated-token"));
    assert_closed(&mut ws).await;

    assert_eq!(get(addr, &status_path(), &[]).await.status, 403);
    assert_eq!(
        get(addr, "/status?token=rotated-token", &[]).await.status,
        200
    );
    let mut ws = try_ws(addr, "rotated-token")
        .await
        .expect("new token connects");
    assert_eq!(next_json(&mut ws).await, hello());
}

#[tokio::test]
async fn token_is_percent_decoded_like_url_search_params() {
    let api = StatusApi::start(StatusApiConfig {
        enabled: true,
        token: SecretString::from("a b/c+d"),
        port: 0,
        app: app(),
        control: false,
        default_avatars: std::sync::Arc::from([]),
    });
    let addr = api.local_addr().expect("listening");
    assert_eq!(
        get(addr, "/status?token=a%20b%2Fc%2Bd", &[]).await.status,
        200
    );
    assert_eq!(
        get(addr, "/status?x=1&token=a+b%2fc%2Bd&y=2", &[])
            .await
            .status,
        200
    );
    assert_eq!(
        get(addr, "/status?token=a%20b%2Fc+d", &[]).await.status,
        403
    );
}

#[tokio::test]
async fn stop_closes_clients_and_the_listener() {
    let (api, addr) = start(true);
    let mut ws = ws_greeted(addr).await;
    api.stop();
    assert_closed(&mut ws).await;
    assert_eq!(api.local_addr(), None);

    let mut refused = false;
    // Polled for up to 30 s: generous for a loaded or parallel CI runner.
    for _ in 0..1500 {
        if TcpStream::connect(addr).await.is_err() {
            refused = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(refused, "listener still accepting after stop");
    api.stop(); // idempotent
    api.publish(Some(payload(false))); // harmless after stop
}

#[tokio::test]
async fn port_in_use_is_reported_not_fatal() {
    let (_first, addr) = start(true);
    let second = StatusApi::start(StatusApiConfig {
        enabled: true,
        token: SecretString::from(TOKEN),
        port: addr.port(),
        app: app(),
        control: false,
        default_avatars: std::sync::Arc::from([]),
    });
    assert_eq!(second.local_addr(), None);
    second.publish(None);
    second.stop();
}

#[test]
fn defaults_match_the_electron_app() {
    assert_eq!(flaxative_status_api::DEFAULT_PORT, 21863);
    assert_eq!(flaxative_status_api::STATUS_API_PATH, "/status");
    let config = StatusApiConfig::new(true, SecretString::from(TOKEN), AppInfo::stable("0.1.0"));
    assert_eq!(config.port, 21863);
    assert_eq!(config.app.channel, "stable");
    assert_eq!(config.app.version, "0.1.0");
    assert!(
        !format!("{config:?}").contains(TOKEN),
        "Debug must redact the token"
    );
}

#[test]
fn payload_roundtrips_as_camel_case() {
    let value = serde_json::to_value(payload(true)).expect("serialize");
    assert_eq!(value, payload_json(true));
    let back: VoiceStatusPayload = serde_json::from_value(value).expect("deserialize");
    assert_eq!(back, payload(true));
    for (state, text) in [
        (VoiceStatusConnectionState::Disconnected, "disconnected"),
        (VoiceStatusConnectionState::Connecting, "connecting"),
        (VoiceStatusConnectionState::Connected, "connected"),
        (VoiceStatusConnectionState::Reconnecting, "reconnecting"),
    ] {
        assert_eq!(serde_json::to_value(state).expect("serialize"), json!(text));
    }
}
