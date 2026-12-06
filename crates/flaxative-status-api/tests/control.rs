//! Companion control (Desktop shell plan, Task 31; spec §11, §18 Q7): the `hello`
//! capabilities, the WebSocket ops forwarded as `CompanionOp`, their rate limit, and the bind
//! error behind the settings' port warning.

use std::io;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use flaxative_status_api::{AppInfo, CompanionOp, StatusApi, StatusApiConfig};
use futures_util::{SinkExt, StreamExt};
use secrecy::SecretString;
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{WebSocketStream, client_async};

const TOKEN: &str = "control-token-0123456789abcdef";
/// A hang bound for what a test expects, generous for a loaded or parallel CI runner.
const WAIT: Duration = Duration::from_secs(30);

type Ws = WebSocketStream<TcpStream>;

fn config(control: bool, port: u16) -> StatusApiConfig {
    StatusApiConfig {
        enabled: true,
        token: SecretString::from(TOKEN),
        port,
        app: AppInfo {
            version: "1.2.3".to_owned(),
            channel: "stable".to_owned(),
            platform: "linux".to_owned(),
        },
        control,
        default_avatars: Arc::from([]),
    }
}

fn start(control: bool) -> (StatusApi, SocketAddr, mpsc::Receiver<CompanionOp>) {
    let api = StatusApi::start(config(control, 0));
    let addr = api.local_addr().expect("listening");
    let ops = api.take_ops().expect("the op channel is handed out once");
    assert!(api.take_ops().is_none(), "and only once");
    (api, addr, ops)
}

async fn ws(addr: SocketAddr) -> Ws {
    let stream = TcpStream::connect(addr).await.expect("connect");
    let (ws, _) = client_async(format!("ws://{addr}/status?token={TOKEN}"), stream)
        .await
        .expect("websocket handshake");
    ws
}

async fn next_json(ws: &mut Ws) -> Value {
    loop {
        let message = timeout(WAIT, ws.next())
            .await
            .expect("message in time")
            .expect("stream still open")
            .expect("valid frame");
        match message {
            Message::Text(text) => return serde_json::from_str(text.as_str()).expect("JSON"),
            Message::Ping(_) | Message::Pong(_) => {}
            other => panic!("unexpected message: {other:?}"),
        }
    }
}

/// Connects and returns the `hello`, with the first `voice_status` consumed.
async fn greeted(addr: SocketAddr) -> (Ws, Value) {
    let mut ws = ws(addr).await;
    let hello = next_json(&mut ws).await;
    assert_eq!(next_json(&mut ws).await["type"], "voice_status");
    (ws, hello)
}

async fn send(ws: &mut Ws, text: &str) {
    ws.send(Message::text(text)).await.expect("send");
}

/// Round-trips a `get_voice_status`: the server handles a client's messages in order, so once
/// the answer is back every op sent before it has been forwarded or dropped.
async fn sync(ws: &mut Ws) {
    send(ws, r#"{"op":"get_voice_status"}"#).await;
    assert_eq!(next_json(ws).await["type"], "voice_status");
}

fn drain(ops: &mut mpsc::Receiver<CompanionOp>) -> Vec<CompanionOp> {
    let mut received = Vec::new();
    while let Ok(op) = ops.try_recv() {
        received.push(op);
    }
    received
}

async fn assert_closed(ws: &mut Ws) {
    loop {
        match timeout(WAIT, ws.next()).await.expect("close in time") {
            None | Some(Err(_)) | Some(Ok(Message::Close(_))) => return,
            Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
            Some(Ok(other)) => panic!("expected close, got {other:?}"),
        }
    }
}

fn hello(control: bool) -> Value {
    let mut hello = json!({
        "type": "hello",
        "version": 1,
        "app": {"version": "1.2.3", "channel": "stable", "platform": "linux"},
    });
    if control {
        hello["capabilities"] = json!(["control"]);
    }
    hello
}

#[tokio::test]
async fn hello_capabilities() {
    let (api, addr, _ops) = start(false);
    let (mut off, greeting) = greeted(addr).await;
    assert_eq!(
        greeting,
        hello(false),
        "no capabilities key while control is off"
    );

    // Switching control on ends the current connections, so clients reconnect and read the
    // new capabilities.
    api.set_control(true);
    assert_closed(&mut off).await;
    let (mut on, greeting) = greeted(addr).await;
    assert_eq!(greeting, hello(true));
    assert_eq!(greeting["version"], 1, "the protocol version stays 1");

    // Setting the same value again changes nothing.
    api.set_control(true);
    sync(&mut on).await;

    api.set_control(false);
    assert_closed(&mut on).await;
    let (_ws, greeting) = greeted(addr).await;
    assert_eq!(greeting, hello(false));

    // Starting with control on announces it from the first hello.
    let (_api, addr, _ops) = start(true);
    let (_ws, greeting) = greeted(addr).await;
    assert_eq!(greeting, hello(true));
}

#[tokio::test]
async fn ops_forwarded_when_enabled() {
    let (_api, addr, mut ops) = start(true);
    let (mut ws, _) = greeted(addr).await;
    for op in [
        r#"{"op":"set_mute","value":true}"#,
        r#"{"op":"set_mute","value":false}"#,
        r#"{"op":"set_deaf","value":true}"#,
        r#"{"value":false,"op":"set_deaf"}"#,
        r#"{"op":"toggle_mute"}"#,
        r#"{"op":"toggle_deaf"}"#,
        r#"{"op":"disconnect"}"#,
        r#"{"op":"toggle_mute","value":"ignored extra field"}"#,
    ] {
        send(&mut ws, op).await;
    }
    sync(&mut ws).await;
    assert_eq!(
        drain(&mut ops),
        [
            CompanionOp::SetMute(true),
            CompanionOp::SetMute(false),
            CompanionOp::SetDeaf(true),
            CompanionOp::SetDeaf(false),
            CompanionOp::ToggleMute,
            CompanionOp::ToggleDeaf,
            CompanionOp::Disconnect,
            CompanionOp::ToggleMute,
        ]
    );
}

#[tokio::test]
async fn ops_ignored_when_disabled() {
    let (api, addr, mut ops) = start(false);
    let (mut ws, _) = greeted(addr).await;
    for op in [
        r#"{"op":"set_mute","value":true}"#,
        r#"{"op":"set_deaf","value":true}"#,
        r#"{"op":"toggle_mute"}"#,
        r#"{"op":"toggle_deaf"}"#,
        r#"{"op":"disconnect"}"#,
    ] {
        send(&mut ws, op).await;
    }
    sync(&mut ws).await;
    assert_eq!(drain(&mut ops), [], "control is off");

    // Turned off after being on: ops stop at once.
    api.set_control(true);
    let (mut ws, _) = greeted(addr).await;
    send(&mut ws, r#"{"op":"toggle_deaf"}"#).await;
    sync(&mut ws).await;
    assert_eq!(drain(&mut ops), [CompanionOp::ToggleDeaf]);
    api.set_control(false);
    let (mut ws, _) = greeted(addr).await;
    send(&mut ws, r#"{"op":"toggle_deaf"}"#).await;
    sync(&mut ws).await;
    assert_eq!(drain(&mut ops), []);
}

#[tokio::test]
async fn op_rate_limited() {
    let (_api, addr, mut ops) = start(true);
    let (mut first, _) = greeted(addr).await;
    for _ in 0..15 {
        send(&mut first, r#"{"op":"toggle_mute"}"#).await;
    }
    sync(&mut first).await;
    assert_eq!(
        drain(&mut ops),
        vec![CompanionOp::ToggleMute; 10],
        "at most 10 ops per second; the rest are dropped"
    );

    // The limit is per client.
    let (mut second, _) = greeted(addr).await;
    for _ in 0..3 {
        send(&mut second, r#"{"op":"toggle_deaf"}"#).await;
    }
    sync(&mut second).await;
    assert_eq!(drain(&mut ops), vec![CompanionOp::ToggleDeaf; 3]);

    // Ignored and unknown messages do not use up the allowance; a second later the first
    // client may act again.
    tokio::time::sleep(Duration::from_millis(1100)).await;
    send(&mut first, r#"{"op":"nope"}"#).await;
    send(&mut first, r#"{"op":"disconnect"}"#).await;
    sync(&mut first).await;
    assert_eq!(drain(&mut ops), [CompanionOp::Disconnect]);
}

#[tokio::test]
async fn unknown_op_ignored() {
    let (_api, addr, mut ops) = start(true);
    let (mut ws, _) = greeted(addr).await;
    for text in [
        "",
        "null",
        "[]",
        "{}",
        "{",
        r#"{"op":1}"#,
        r#"{"op":"mute"}"#,
        r#"{"op":"TOGGLE_MUTE"}"#,
        r#"{"op":"set_mute"}"#,
        r#"{"op":"set_mute","value":"true"}"#,
        r#"{"op":"set_mute","value":1}"#,
        r#"{"op":"set_deaf","value":null}"#,
        r#"{"op":"subscribe"}"#,
    ] {
        send(&mut ws, text).await;
    }
    ws.send(Message::binary(br#"{"op":"toggle_mute"}"#.to_vec()))
        .await
        .expect("send binary");
    sync(&mut ws).await;
    assert_eq!(drain(&mut ops), [], "nothing understood, nothing forwarded");
    // The connection survives all of it.
    send(&mut ws, r#"{"op":"toggle_mute"}"#).await;
    sync(&mut ws).await;
    assert_eq!(drain(&mut ops), [CompanionOp::ToggleMute]);
}

#[tokio::test]
async fn bind_error_reported() {
    let holder = std::net::TcpListener::bind("127.0.0.1:0").expect("bind holder");
    let port = holder.local_addr().expect("holder addr").port();
    let api = StatusApi::start(config(false, port));
    assert_eq!(api.local_addr(), None);
    assert_eq!(api.bind_error(), Some(io::ErrorKind::AddrInUse));

    api.set_enabled(false);
    assert_eq!(api.bind_error(), None, "no warning while the API is off");
    api.set_enabled(true);
    assert_eq!(api.bind_error(), Some(io::ErrorKind::AddrInUse));

    drop(holder);
    api.set_enabled(false);
    api.set_enabled(true);
    assert_eq!(api.local_addr().map(|addr| addr.port()), Some(port));
    assert_eq!(api.bind_error(), None, "listening: nothing to warn about");
}
