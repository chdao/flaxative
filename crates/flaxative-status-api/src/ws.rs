//! One WebSocket client: forwards queued pushes, answers `get_voice_status`, hands control
//! ops to the runtime (rate-limited), keeps the heartbeat and drops clients that go silent or
//! stop reading.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio::time::{Instant, MissedTickBehavior, interval_at, timeout};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::protocol::{Role, WebSocketConfig};
use tokio_tungstenite::tungstenite::{Bytes, Message, Utf8Bytes};

use crate::server::Shared;
use crate::{CompanionOp, MAX_OPS_PER_SECOND};

/// Clients only send small control frames and short JSON requests.
const MAX_INBOUND_MESSAGE_BYTES: usize = 64 * 1024;

/// Serves an already-upgraded connection until it ends, then frees its client slot.
///
/// `leftover` is whatever the client sent after its handshake request before we took over.
/// `outbound` is the queue [`Shared`] pushes into; when `Shared` drops the sending half
/// (token rotation, disable, stop, or this client fell too far behind) the client is closed.
pub(crate) async fn run_client(
    shared: Arc<Shared>,
    id: u64,
    stream: TcpStream,
    leftover: Vec<u8>,
    mut outbound: mpsc::Receiver<Utf8Bytes>,
) {
    let config = WebSocketConfig::default()
        .max_message_size(Some(MAX_INBOUND_MESSAGE_BYTES))
        .max_frame_size(Some(MAX_INBOUND_MESSAGE_BYTES));
    let mut ws =
        WebSocketStream::from_partially_read(stream, leftover, Role::Server, Some(config)).await;
    serve(&shared, id, &mut ws, &mut outbound).await;
    shared.unregister(id);
}

async fn serve(
    shared: &Shared,
    id: u64,
    ws: &mut WebSocketStream<TcpStream>,
    outbound: &mut mpsc::Receiver<Utf8Bytes>,
) {
    let timings = shared.timings();
    let mut heartbeat = interval_at(
        Instant::now() + timings.heartbeat_interval,
        timings.heartbeat_interval,
    );
    heartbeat.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut last_seen = Instant::now();
    let mut limiter = OpLimiter::default();

    loop {
        tokio::select! {
            queued = outbound.recv() => match queued {
                Some(text) => {
                    if !send(ws, Message::Text(text), timings.write_timeout).await {
                        return;
                    }
                }
                None => {
                    // Disconnected by the server: say goodbye, but do not wait on a dead peer.
                    let _ = timeout(timings.write_timeout, ws.close(None)).await;
                    return;
                }
            },
            inbound = ws.next() => match inbound {
                Some(Ok(message)) => {
                    last_seen = Instant::now();
                    match message {
                        Message::Text(text) => match Request::parse(text.as_str()) {
                            Some(Request::GetVoiceStatus) => shared.reply_voice_status(id),
                            // Ignored while control is off, without using up the allowance.
                            Some(Request::Op(op))
                                if shared.control() && limiter.allow(Instant::now()) =>
                            {
                                shared.forward_op(op);
                            }
                            Some(Request::Op(_)) | None => {}
                        },
                        Message::Close(_) => {
                            // tungstenite queued the close reply; get it on the wire.
                            let _ = timeout(timings.write_timeout, ws.flush()).await;
                            return;
                        }
                        // Pings are answered by tungstenite; pongs only count as a sign of life.
                        _ => {}
                    }
                }
                Some(Err(_)) | None => return,
            },
            _ = heartbeat.tick() => {
                if last_seen.elapsed() > timings.heartbeat_timeout {
                    return;
                }
                if !send(ws, Message::Ping(Bytes::new()), timings.write_timeout).await {
                    return;
                }
            }
        }
    }
}

/// Writes one message. `false` means the client is gone or not reading and must be dropped.
async fn send(ws: &mut WebSocketStream<TcpStream>, message: Message, limit: Duration) -> bool {
    matches!(timeout(limit, ws.send(message)).await, Ok(Ok(())))
}

/// What a client can ask for. Anything else is ignored, as the Electron app ignores unknown
/// ops.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Request {
    /// `{"op":"get_voice_status"}`: send the current status again.
    GetVoiceStatus,
    /// A control op (Desktop shell spec §11): `set_mute` / `set_deaf` with a boolean
    /// `"value"`, `toggle_mute`, `toggle_deaf`, `disconnect`.
    Op(CompanionOp),
}

impl Request {
    fn parse(text: &str) -> Option<Request> {
        let message = serde_json::from_str::<serde_json::Value>(text).ok()?;
        let value = || message.get("value").and_then(serde_json::Value::as_bool);
        Some(match message.get("op")?.as_str()? {
            "get_voice_status" => Request::GetVoiceStatus,
            "set_mute" => Request::Op(CompanionOp::SetMute(value()?)),
            "set_deaf" => Request::Op(CompanionOp::SetDeaf(value()?)),
            "toggle_mute" => Request::Op(CompanionOp::ToggleMute),
            "toggle_deaf" => Request::Op(CompanionOp::ToggleDeaf),
            "disconnect" => Request::Op(CompanionOp::Disconnect),
            _ => return None,
        })
    }
}

/// At most [`MAX_OPS_PER_SECOND`] ops in any one-second window; the rest are dropped.
#[derive(Debug, Default)]
struct OpLimiter {
    /// When the last allowed ops were taken, oldest first; never more than the limit.
    recent: VecDeque<Instant>,
}

impl OpLimiter {
    const WINDOW: Duration = Duration::from_secs(1);

    fn allow(&mut self, now: Instant) -> bool {
        while self
            .recent
            .front()
            .is_some_and(|&taken| now.saturating_duration_since(taken) >= Self::WINDOW)
        {
            self.recent.pop_front();
        }
        if self.recent.len() >= MAX_OPS_PER_SECOND {
            return false;
        }
        self.recent.push_back(now);
        true
    }
}

#[cfg(test)]
mod tests {
    use std::net::SocketAddr;

    use secrecy::SecretString;
    use tokio_tungstenite::client_async;

    use super::*;
    use crate::server::Timings;
    use crate::{AppInfo, StatusApi, StatusApiConfig};

    /// A hang bound for what a test expects, generous for a loaded or parallel CI runner.
    const WAIT: Duration = Duration::from_secs(30);

    fn start(timings: Timings) -> (StatusApi, SocketAddr) {
        let config = StatusApiConfig {
            enabled: true,
            token: SecretString::from("t"),
            port: 0,
            app: AppInfo::stable("0.0.0"),
            control: false,
            default_avatars: Arc::from([]),
        };
        let api = StatusApi::start_with(config, timings);
        let addr = api.local_addr().expect("listening");
        (api, addr)
    }

    async fn connect(addr: SocketAddr) -> WebSocketStream<TcpStream> {
        let stream = TcpStream::connect(addr).await.expect("connect");
        let (ws, _) = client_async(format!("ws://{addr}/status?token=t"), stream)
            .await
            .expect("handshake");
        ws
    }

    #[test]
    fn requests_are_recognised_exactly() {
        assert_eq!(
            Request::parse(r#"{"op":"get_voice_status"}"#),
            Some(Request::GetVoiceStatus)
        );
        assert_eq!(
            Request::parse(r#"{"extra":1,"op":"get_voice_status"}"#),
            Some(Request::GetVoiceStatus)
        );
        assert_eq!(
            Request::parse(r#"{"op":"set_mute","value":true}"#),
            Some(Request::Op(CompanionOp::SetMute(true)))
        );
        assert_eq!(
            Request::parse(r#"{"op":"set_deaf","value":false}"#),
            Some(Request::Op(CompanionOp::SetDeaf(false)))
        );
        assert_eq!(
            Request::parse(r#"{"op":"disconnect"}"#),
            Some(Request::Op(CompanionOp::Disconnect))
        );
        for text in [
            "",
            "null",
            "7",
            "[]",
            "{}",
            r#"{"op":1}"#,
            r#"{"op":"other"}"#,
            r#"{"op":"set_mute"}"#,
            r#"{"op":"set_deaf","value":"true"}"#,
            "{",
        ] {
            assert_eq!(Request::parse(text), None, "{text}");
        }
    }

    #[test]
    fn op_limiter_allows_ten_per_rolling_second() {
        let mut limiter = OpLimiter::default();
        let start = Instant::now();
        let at = |millis: u64| start + Duration::from_millis(millis);
        for n in 0..10 {
            assert!(limiter.allow(at(n * 10)), "op {n}");
        }
        assert!(!limiter.allow(at(100)));
        assert!(
            !limiter.allow(at(999)),
            "the first op is not a second old yet"
        );
        assert!(limiter.allow(at(1000)), "the first op left the window");
        assert!(!limiter.allow(at(1005)));
        assert!(limiter.allow(at(1010)));
        assert!(limiter.allow(at(5000)), "a quiet client starts afresh");
    }

    #[test]
    fn production_timings_match_the_electron_app() {
        let timings = Timings::default();
        assert_eq!(timings.heartbeat_interval, Duration::from_secs(15));
        assert_eq!(timings.heartbeat_timeout, Duration::from_secs(45));
    }

    #[tokio::test]
    async fn pings_are_sent_on_the_heartbeat_interval() {
        let (_api, addr) = start(Timings {
            heartbeat_interval: Duration::from_millis(50),
            heartbeat_timeout: Duration::from_secs(60),
            write_timeout: Duration::from_secs(5),
            ..Timings::default()
        });
        let mut ws = connect(addr).await;
        let mut pings = 0;
        while pings < 3 {
            let message = timeout(WAIT, ws.next())
                .await
                .expect("in time")
                .expect("open")
                .expect("frame");
            if message.is_ping() {
                pings += 1;
            }
        }
    }

    #[tokio::test]
    async fn silent_client_is_dropped_and_frees_its_slot() {
        let (api, addr) = start(Timings {
            heartbeat_interval: Duration::from_millis(50),
            heartbeat_timeout: Duration::from_millis(200),
            write_timeout: Duration::from_secs(5),
            ..Timings::default()
        });
        // Completes the handshake, then never reads or writes again: no pongs reach the server.
        let ws = connect(addr).await;
        assert_eq!(api.shared.client_count(), 1);
        let deadline = Instant::now() + WAIT;
        while api.shared.client_count() != 0 {
            assert!(Instant::now() < deadline, "silent client was never dropped");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        drop(ws);
    }

    #[tokio::test]
    async fn responsive_client_survives_the_silence_timeout() {
        let (api, addr) = start(Timings {
            heartbeat_interval: Duration::from_millis(40),
            // Several intervals of slack, so that a busy runner's late read is not silence;
            // the client is still watched for three times the timeout.
            heartbeat_timeout: Duration::from_millis(500),
            write_timeout: Duration::from_secs(5),
            ..Timings::default()
        });
        let mut ws = connect(addr).await;
        // Reading lets the client library answer each ping with a pong.
        let until = Instant::now() + Duration::from_millis(1500);
        while Instant::now() < until {
            match timeout(Duration::from_millis(50), ws.next()).await {
                Ok(Some(Ok(_))) | Err(_) => {}
                Ok(other) => panic!("connection ended early: {other:?}"),
            }
            ws.flush().await.expect("flush pong");
        }
        assert_eq!(api.shared.client_count(), 1);
    }

    #[tokio::test]
    async fn client_that_stops_reading_is_dropped_when_its_queue_fills() {
        let (api, addr) = start(Timings::default());
        let ws = connect(addr).await;
        assert_eq!(api.shared.client_count(), 1);
        // Far more pushes than the queue and the socket buffers hold; the client reads none.
        let filler = "x".repeat(64 * 1024);
        for round in 0..2_000u32 {
            api.shared.broadcast_raw(format!("{round}{filler}"));
            if api.shared.client_count() == 0 {
                break;
            }
            tokio::task::yield_now().await;
        }
        assert_eq!(api.shared.client_count(), 0, "slow reader kept its slot");
        drop(ws);
    }
}
