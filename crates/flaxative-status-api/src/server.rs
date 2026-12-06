//! Shared server state, the accept loop and the minimal HTTP/1.1 front end.
//!
//! The server answers two paths (`/status` and the default avatars), so instead of an HTTP
//! framework it reads the request head itself (as the Electron app's Node `http` server
//! effectively does for this API), then either writes a one-shot response and closes, or
//! completes the WebSocket handshake and hands the socket to [`crate::ws`].

use std::collections::HashMap;
use std::io;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use bytes::Bytes;
use secrecy::{ExposeSecret, SecretString};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::runtime::Handle;
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc};
use tokio::task::JoinHandle;
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::Utf8Bytes;
use tokio_tungstenite::tungstenite::handshake::derive_accept_key;

use crate::payload::{self, VoiceStatusPayload};
use crate::{
    AppInfo, CompanionOp, DEFAULT_AVATARS_PATH, MAX_CLIENTS, STATUS_API_PATH, StatusApiConfig, ws,
};

/// Largest request head accepted (request line + headers), as Node's default.
const MAX_REQUEST_HEAD_BYTES: usize = 16 * 1024;
/// A connection that has not sent its full request head by then is closed.
const REQUEST_HEAD_TIMEOUT: Duration = Duration::from_secs(10);
/// Connections allowed in the request phase at once (WebSocket clients are counted separately).
const MAX_PENDING_REQUESTS: usize = 64;
/// Pushes queued per WebSocket client. A client this far behind has stopped reading and is
/// dropped; it is expected to reconnect.
const CLIENT_QUEUE_MESSAGES: usize = 64;
/// Control ops queued for the runtime; ops that find it full are dropped.
const OPS_QUEUE: usize = 64;
/// Default avatars are the same images for the life of the process.
const AVATAR_HEADERS: &str = "Content-Type: image/png\r\nCache-Control: max-age=86400\r\n";
/// Hostnames a `http(s)` `Origin` may have.
const LOOPBACK_HOSTNAMES: [&str; 3] = ["127.0.0.1", "localhost", "[::1]"];

/// Heartbeat timing; only tests use anything but the default.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Timings {
    /// A PING is sent to every client this often.
    pub(crate) heartbeat_interval: Duration,
    /// A client that sent nothing (not even a PONG) for this long is dropped.
    pub(crate) heartbeat_timeout: Duration,
    /// A single write that does not complete in this time means the client stopped reading.
    pub(crate) write_timeout: Duration,
    /// While enabled but unable to bind (port taken), binding is retried this often.
    pub(crate) bind_retry: Duration,
}

impl Default for Timings {
    fn default() -> Self {
        Self {
            heartbeat_interval: Duration::from_secs(15),
            heartbeat_timeout: Duration::from_secs(45),
            write_timeout: Duration::from_secs(15),
            bind_retry: Duration::from_secs(5),
        }
    }
}

/// State shared by the [`crate::StatusApi`] handle and every connection task.
pub(crate) struct Shared {
    app: AppInfo,
    timings: Timings,
    default_avatars: Arc<[Bytes]>,
    ops: mpsc::Sender<CompanionOp>,
    ops_receiver: Mutex<Option<mpsc::Receiver<CompanionOp>>>,
    state: Mutex<State>,
}

struct State {
    enabled: bool,
    stopped: bool,
    control: bool,
    token: SecretString,
    status: Option<VoiceStatusPayload>,
    /// JSON of `status`, kept to detect changes.
    status_json: String,
    clients: HashMap<u64, mpsc::Sender<Utf8Bytes>>,
    next_client_id: u64,
}

/// Why a request was not let through.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Denied {
    Disabled,
    Forbidden,
}

/// Why a WebSocket client could not be admitted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RegisterError {
    Unavailable,
    Full,
}

impl Shared {
    pub(crate) fn new(config: StatusApiConfig, timings: Timings) -> Self {
        let (ops, ops_receiver) = mpsc::channel(OPS_QUEUE);
        Self {
            app: config.app,
            timings,
            default_avatars: config.default_avatars,
            ops,
            ops_receiver: Mutex::new(Some(ops_receiver)),
            state: Mutex::new(State {
                enabled: config.enabled,
                stopped: false,
                control: config.control,
                token: config.token,
                status: None,
                status_json: payload::status_json(None),
                clients: HashMap::new(),
                next_client_id: 0,
            }),
        }
    }

    pub(crate) fn timings(&self) -> Timings {
        self.timings
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn publish(&self, status: Option<VoiceStatusPayload>) {
        let json = payload::status_json(status.as_ref());
        let mut state = self.state();
        if json == state.status_json {
            return;
        }
        let message = Utf8Bytes::from(payload::voice_status_json(status.as_ref()));
        state.status = status;
        state.status_json = json;
        state.broadcast(&message);
    }

    pub(crate) fn set_token(&self, token: SecretString) {
        let mut state = self.state();
        state.token = token;
        state.clients.clear();
    }

    pub(crate) fn set_enabled(&self, enabled: bool) {
        let mut state = self.state();
        state.enabled = enabled;
        if !enabled {
            state.clients.clear();
        }
    }

    pub(crate) fn set_control(&self, control: bool) {
        let mut state = self.state();
        if state.control != control {
            state.control = control;
            state.clients.clear();
        }
    }

    pub(crate) fn control(&self) -> bool {
        self.state().control
    }

    pub(crate) fn take_ops(&self) -> Option<mpsc::Receiver<CompanionOp>> {
        self.ops_receiver
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
    }

    /// Hands a client's control op to the runtime, unless control is off (or went off since
    /// the client's check) or nobody is reading.
    pub(crate) fn forward_op(&self, op: CompanionOp) {
        let state = self.state();
        if state.control && state.enabled && !state.stopped && self.ops.try_send(op).is_err() {
            tracing::debug!("status API control op dropped: the runtime is not reading");
        }
    }

    /// Whether the port should be held: enabled and not stopped, as the Electron app listens
    /// only while the API is enabled.
    pub(crate) fn wants_listener(&self) -> bool {
        let state = self.state();
        state.enabled && !state.stopped
    }

    pub(crate) fn stop(&self) {
        let mut state = self.state();
        state.stopped = true;
        state.clients.clear();
    }

    /// Queues the current `voice_status` for one client, in order with the pushes.
    pub(crate) fn reply_voice_status(&self, id: u64) {
        let mut state = self.state();
        let message = Utf8Bytes::from(payload::voice_status_json(state.status.as_ref()));
        let delivered = state
            .clients
            .get(&id)
            .is_some_and(|client| client.try_send(message).is_ok());
        if !delivered {
            state.clients.remove(&id);
        }
    }

    pub(crate) fn unregister(&self, id: u64) {
        self.state().clients.remove(&id);
    }

    #[cfg(test)]
    pub(crate) fn client_count(&self) -> usize {
        self.state().clients.len()
    }

    #[cfg(test)]
    pub(crate) fn broadcast_raw(&self, text: String) {
        self.state().broadcast(&Utf8Bytes::from(text));
    }

    /// The Electron app's `authorize`: disabled, then origin, then token.
    fn authorize(&self, request: &Request) -> Result<(), Denied> {
        let state = self.state();
        if !state.enabled || state.stopped {
            return Err(Denied::Disabled);
        }
        if !request.header_values("origin").all(is_allowed_origin) {
            return Err(Denied::Forbidden);
        }
        let presented = request.query_param("token");
        if !tokens_match(presented.as_deref(), state.token.expose_secret().as_bytes()) {
            return Err(Denied::Forbidden);
        }
        Ok(())
    }

    fn snapshot_json(&self) -> String {
        let state = self.state();
        payload::snapshot_json(&self.app, state.control, state.status.as_ref())
    }

    /// Takes a client slot. The greeting (`hello`, then the current `voice_status`) is queued
    /// under the same lock as the registration, so no push can be missed or reordered.
    fn register(&self) -> Result<(u64, mpsc::Receiver<Utf8Bytes>), RegisterError> {
        let mut state = self.state();
        if !state.enabled || state.stopped {
            return Err(RegisterError::Unavailable);
        }
        if state.clients.len() >= MAX_CLIENTS {
            return Err(RegisterError::Full);
        }
        let (sender, receiver) = mpsc::channel(CLIENT_QUEUE_MESSAGES);
        let hello = Utf8Bytes::from(payload::hello_json(&self.app, state.control));
        let voice_status = Utf8Bytes::from(payload::voice_status_json(state.status.as_ref()));
        // Cannot fail: the queue is new and holds more than two messages.
        let _ = sender.try_send(hello);
        let _ = sender.try_send(voice_status);
        let id = state.next_client_id;
        state.next_client_id = state.next_client_id.wrapping_add(1);
        state.clients.insert(id, sender);
        Ok((id, receiver))
    }
}

impl State {
    /// Queues `message` for every client; clients whose queue is full or gone are dropped.
    fn broadcast(&mut self, message: &Utf8Bytes) {
        self.clients
            .retain(|_, client| client.try_send(message.clone()).is_ok());
    }
}

/// Binds `127.0.0.1:port` and spawns the accept loop on `runtime`. Aborting the returned task
/// drops the listener and frees the port.
pub(crate) fn spawn(
    shared: Arc<Shared>,
    port: u16,
    runtime: &Handle,
) -> io::Result<(SocketAddr, JoinHandle<()>)> {
    let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, port))?;
    listener.set_nonblocking(true)?;
    let addr = listener.local_addr()?;
    let listener = {
        let _guard = runtime.enter();
        TcpListener::from_std(listener)?
    };
    Ok((addr, runtime.spawn(accept_loop(shared, listener))))
}

async fn accept_loop(shared: Arc<Shared>, listener: TcpListener) {
    let pending = Arc::new(Semaphore::new(MAX_PENDING_REQUESTS));
    loop {
        match listener.accept().await {
            Ok((stream, peer)) => {
                // Over the limit the connection is simply closed.
                if let Ok(permit) = Arc::clone(&pending).try_acquire_owned() {
                    tokio::spawn(handle_connection(Arc::clone(&shared), stream, peer, permit));
                }
            }
            Err(err) => {
                // Typically out of file descriptors; back off instead of spinning.
                tracing::debug!("status API accept failed: {err}");
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        }
    }
}

async fn handle_connection(
    shared: Arc<Shared>,
    mut stream: TcpStream,
    peer: SocketAddr,
    permit: OwnedSemaphorePermit,
) {
    let _ = stream.set_nodelay(true);
    let (head, leftover) = match timeout(REQUEST_HEAD_TIMEOUT, read_head(&mut stream)).await {
        Ok(Ok(HeadRead::Complete { head, leftover })) => (head, leftover),
        Ok(Ok(HeadRead::TooLarge)) => {
            respond(
                stream,
                &Response::empty("431 Request Header Fields Too Large"),
            )
            .await;
            return;
        }
        // Closed early, I/O error or too slow: nothing to answer.
        Ok(Ok(HeadRead::Closed)) | Ok(Err(_)) | Err(_) => return,
    };
    let Some(request) = Request::parse(&head) else {
        respond(stream, &Response::empty("400 Bad Request")).await;
        return;
    };

    match route(&shared, peer, &request) {
        Route::Respond(response) => respond(stream, &response).await,
        Route::Upgrade { accept_key } => {
            let (id, outbound) = match shared.register() {
                Ok(client) => client,
                Err(RegisterError::Full) => {
                    respond(stream, &Response::empty("503 Service Unavailable")).await;
                    return;
                }
                Err(RegisterError::Unavailable) => {
                    respond(stream, &Response::empty("404 Not Found")).await;
                    return;
                }
            };
            let switching = format!(
                "HTTP/1.1 101 Switching Protocols\r\n\
                 Upgrade: websocket\r\n\
                 Connection: Upgrade\r\n\
                 Sec-WebSocket-Accept: {accept_key}\r\n\r\n"
            );
            let written =
                timeout(REQUEST_HEAD_TIMEOUT, stream.write_all(switching.as_bytes())).await;
            if !matches!(written, Ok(Ok(()))) {
                shared.unregister(id);
                return;
            }
            drop(permit);
            ws::run_client(shared, id, stream, leftover, outbound).await;
        }
    }
}

enum Route {
    Respond(Response),
    Upgrade { accept_key: String },
}

/// The paths the server answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Resource {
    Status,
    /// `/avatars/default/<stem>.png`; `None` when the stem is not a plain decimal index.
    DefaultAvatar(Option<usize>),
}

impl Resource {
    fn of(path: &str) -> Option<Resource> {
        if path == STATUS_API_PATH {
            return Some(Resource::Status);
        }
        let stem = path
            .strip_prefix(DEFAULT_AVATARS_PATH)?
            .strip_suffix(".png")?;
        Some(Resource::DefaultAvatar(parse_index(stem)))
    }
}

/// A decimal index without sign or leading zeros (`0`, `1`, … but not `01` or `+1`).
fn parse_index(stem: &str) -> Option<usize> {
    let canonical = !stem.is_empty()
        && stem.bytes().all(|b| b.is_ascii_digit())
        && (stem == "0" || !stem.starts_with('0'));
    canonical.then(|| stem.parse().ok()).flatten()
}

/// Decides what a request gets, in the Electron app's order: loopback peer, path,
/// enabled/origin/token, then the WebSocket handshake or the method. The default avatars
/// (Desktop shell spec §11) take the same checks; an unknown index is only revealed as `404`
/// to a client with the token.
fn route(shared: &Shared, peer: SocketAddr, request: &Request) -> Route {
    if !peer.ip().to_canonical().is_loopback() {
        return Route::Respond(Response::empty("403 Forbidden"));
    }
    let Some(resource) = Resource::of(request.path()) else {
        return Route::Respond(Response::empty("404 Not Found"));
    };
    match shared.authorize(request) {
        Ok(()) => {}
        Err(Denied::Disabled) => return Route::Respond(Response::empty("404 Not Found")),
        Err(Denied::Forbidden) => return Route::Respond(Response::empty("403 Forbidden")),
    }
    if let Resource::DefaultAvatar(index) = resource {
        return Route::Respond(default_avatar(shared, request, index));
    }
    if request.wants_upgrade() {
        let key = request.header("sec-websocket-key");
        let websocket = request
            .header("upgrade")
            .is_some_and(|v| v.eq_ignore_ascii_case("websocket"));
        let version_13 = request.header("sec-websocket-version") == Some("13");
        return match key {
            Some(key) if websocket && version_13 && request.method == "GET" => Route::Upgrade {
                accept_key: derive_accept_key(key.as_bytes()),
            },
            _ => Route::Respond(Response::empty("400 Bad Request")),
        };
    }
    if request.method != "GET" {
        return Route::Respond(Response::method_not_allowed());
    }
    Route::Respond(Response {
        status: "200 OK",
        headers: "Content-Type: application/json\r\nCache-Control: no-store\r\n",
        body: Bytes::from(shared.snapshot_json()),
    })
}

/// An authorised request for default avatar `index`: there is no WebSocket here, and only
/// GET is answered.
fn default_avatar(shared: &Shared, request: &Request, index: Option<usize>) -> Response {
    if request.wants_upgrade() {
        return Response::empty("404 Not Found");
    }
    if request.method != "GET" {
        return Response::method_not_allowed();
    }
    match index.and_then(|index| shared.default_avatars.get(index)) {
        Some(image) => Response {
            status: "200 OK",
            headers: AVATAR_HEADERS,
            body: image.clone(),
        },
        None => Response::empty("404 Not Found"),
    }
}

struct Response {
    status: &'static str,
    /// Extra header lines, each ending in `\r\n`.
    headers: &'static str,
    body: Bytes,
}

impl Response {
    fn empty(status: &'static str) -> Self {
        Self {
            status,
            headers: "",
            body: Bytes::new(),
        }
    }

    fn method_not_allowed() -> Self {
        Self {
            status: "405 Method Not Allowed",
            headers: "Allow: GET\r\n",
            body: Bytes::new(),
        }
    }
}

/// Writes a one-shot response and closes the connection.
async fn respond(mut stream: TcpStream, response: &Response) {
    let Response {
        status,
        headers,
        body,
    } = response;
    let head = format!(
        "HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let finish = async {
        stream.write_all(head.as_bytes()).await?;
        stream.write_all(body).await?;
        stream.shutdown().await?;
        // Swallow what the client may still be sending (a request body we never read): closing
        // with unread data would reset the connection and could cost the client our response.
        let mut sink = [0u8; 1024];
        let mut drained = 0;
        while drained < MAX_REQUEST_HEAD_BYTES * 4 {
            match stream.read(&mut sink).await? {
                0 => break,
                read => drained += read,
            }
        }
        io::Result::Ok(())
    };
    let _ = timeout(Duration::from_secs(2), finish).await;
}

enum HeadRead {
    /// `head` ends with the blank line; `leftover` is whatever followed it in the same reads.
    Complete {
        head: Vec<u8>,
        leftover: Vec<u8>,
    },
    TooLarge,
    Closed,
}

async fn read_head(stream: &mut TcpStream) -> io::Result<HeadRead> {
    let mut buffer = Vec::with_capacity(1024);
    let mut chunk = [0u8; 1024];
    loop {
        let read = stream.read(&mut chunk).await?;
        if read == 0 {
            return Ok(HeadRead::Closed);
        }
        // The terminator may straddle two reads: rescan the last three old bytes too.
        let scan_from = buffer.len().saturating_sub(3);
        buffer.extend_from_slice(&chunk[..read]);
        if let Some(found) = buffer[scan_from..]
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
        {
            let end = scan_from + found + 4;
            if end > MAX_REQUEST_HEAD_BYTES {
                return Ok(HeadRead::TooLarge);
            }
            let leftover = buffer.split_off(end);
            return Ok(HeadRead::Complete {
                head: buffer,
                leftover,
            });
        }
        if buffer.len() > MAX_REQUEST_HEAD_BYTES {
            return Ok(HeadRead::TooLarge);
        }
    }
}

/// A parsed request head. Header names are lower-cased, values trimmed.
#[derive(Debug)]
struct Request {
    method: String,
    target: String,
    headers: Vec<(String, String)>,
}

impl Request {
    fn parse(head: &[u8]) -> Option<Request> {
        let text = std::str::from_utf8(head).ok()?;
        let mut lines = text.split("\r\n");
        let mut request_line = lines.next()?.split(' ');
        let method = request_line.next()?;
        let target = request_line.next()?;
        let version = request_line.next()?;
        let well_formed = request_line.next().is_none()
            && !method.is_empty()
            && method.bytes().all(|b| b.is_ascii_uppercase())
            && target.starts_with('/')
            && !target.bytes().any(|b| b.is_ascii_control())
            && version.starts_with("HTTP/1.");
        if !well_formed {
            return None;
        }
        let mut headers = Vec::new();
        for line in lines.filter(|line| !line.is_empty()) {
            let (name, value) = line.split_once(':')?;
            if name.is_empty()
                || name
                    .bytes()
                    .any(|b| b.is_ascii_whitespace() || b.is_ascii_control())
            {
                return None;
            }
            headers.push((name.to_ascii_lowercase(), value.trim().to_owned()));
        }
        Some(Request {
            method: method.to_owned(),
            target: target.to_owned(),
            headers,
        })
    }

    fn header_values<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a str> {
        self.headers
            .iter()
            .filter(move |(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    /// `Connection: upgrade` together with an `Upgrade` header, as Node decides it.
    fn wants_upgrade(&self) -> bool {
        self.header("upgrade").is_some()
            && self
                .header_values("connection")
                .flat_map(|value| value.split(','))
                .any(|token| token.trim().eq_ignore_ascii_case("upgrade"))
    }

    fn path(&self) -> &str {
        let end = self.target.find(['?', '#']).unwrap_or(self.target.len());
        &self.target[..end]
    }

    fn query(&self) -> &str {
        let without_fragment = self.target.split('#').next().unwrap_or("");
        without_fragment
            .split_once('?')
            .map_or("", |(_, query)| query)
    }

    /// First value of a query parameter, decoded as `URLSearchParams.get` would.
    fn query_param(&self, name: &str) -> Option<Vec<u8>> {
        self.query().split('&').find_map(|pair| {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            (form_decode(key) == name.as_bytes()).then(|| form_decode(value))
        })
    }
}

/// `application/x-www-form-urlencoded` decoding: `+` is a space, `%XX` a byte; malformed
/// escapes are kept literally.
fn form_decode(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        let escaped = (byte == b'%')
            .then(|| {
                Some((
                    hex_value(*bytes.get(index + 1)?)?,
                    hex_value(*bytes.get(index + 2)?)?,
                ))
            })
            .flatten();
        match escaped {
            Some((high, low)) => {
                decoded.push(high << 4 | low);
                index += 3;
            }
            None => {
                decoded.push(if byte == b'+' { b' ' } else { byte });
                index += 1;
            }
        }
    }
    decoded
}

fn hex_value(byte: u8) -> Option<u8> {
    char::from(byte)
        .to_digit(16)
        .and_then(|digit| u8::try_from(digit).ok())
}

/// Constant-time comparison of the presented token with the expected one. A missing or empty
/// token never matches (so an empty configured token admits nobody).
fn tokens_match(presented: Option<&[u8]>, expected: &[u8]) -> bool {
    let Some(presented) = presented.filter(|token| !token.is_empty()) else {
        return false;
    };
    if presented.len() != expected.len() {
        return false;
    }
    let difference = presented
        .iter()
        .zip(expected)
        .fold(0u8, |acc, (a, b)| acc | (a ^ b));
    std::hint::black_box(difference) == 0
}

/// Web pages must never read who the user is in voice with, so browser origins are refused
/// unless they are local. Allowed: no `Origin`, `null`, any non-http(s) scheme (native apps,
/// extensions), or an http(s) origin whose host is `127.0.0.1`, `localhost` or `[::1]`.
///
/// The Electron app uses the WHATWG URL parser here. This parser is deliberately stricter:
/// anything it does not understand (and exotic spellings such as `http://127.1`) is refused.
fn is_allowed_origin(origin: &str) -> bool {
    let origin = origin.trim();
    if origin.is_empty() || origin == "null" {
        return true;
    }
    let Some((scheme, rest)) = origin.split_once(':') else {
        return false;
    };
    let valid_scheme = scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
    if !valid_scheme {
        return false;
    }
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return true;
    }
    let rest = rest.trim_start_matches(['/', '\\']);
    let authority = rest.split(['/', '\\', '?', '#']).next().unwrap_or("");
    let host_port = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host_port)| host_port);
    let (host, port) = if host_port.starts_with('[') {
        match host_port.split_once(']') {
            Some((host, after)) => (&host_port[..=host.len()], after.strip_prefix(':')),
            None => return false,
        }
    } else {
        match host_port.rsplit_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (host_port, None),
        }
    };
    if host_port.starts_with('[') && host_port.len() > host.len() && port.is_none() {
        return false; // junk after the closing bracket
    }
    if port.is_some_and(|port| !port.bytes().all(|b| b.is_ascii_digit())) {
        return false;
    }
    let host = host.to_ascii_lowercase();
    LOOPBACK_HOSTNAMES.contains(&host.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(head: &str) -> Request {
        Request::parse(head.as_bytes()).expect("well-formed request")
    }

    #[test]
    fn origin_rule() {
        for origin in [
            "",
            "null",
            "http://localhost",
            "http://localhost/",
            "HTTP://LocalHost:3000",
            "https://127.0.0.1",
            "http://127.0.0.1:21863",
            "http://[::1]",
            "https://[::1]:8443",
            "app://fluxer",
            "file://",
            "chrome-extension://abcdef",
            "tauri://localhost",
        ] {
            assert!(is_allowed_origin(origin), "{origin:?} should be allowed");
        }
        for origin in [
            "https://example.com",
            "http://example.com:80",
            "http://localhost.example.com",
            "http://example.com/localhost",
            "http://localhost@example.com",
            "http://example.com#@localhost",
            "http://example.com?@localhost",
            "http://example.com\\@localhost",
            "http://127.0.0.1.example.com",
            "http://127.0.0.2",
            "http://[::2]",
            "http://[::1]evil.com",
            "http://[::1",
            "http://localhost:evil",
            "http://",
            "http:",
            "localhost",
            "//localhost",
            "1http://localhost",
            "not a url",
        ] {
            assert!(!is_allowed_origin(origin), "{origin:?} should be refused");
        }
    }

    #[test]
    fn token_comparison() {
        assert!(tokens_match(Some(b"secret"), b"secret"));
        assert!(!tokens_match(Some(b"secreT"), b"secret"));
        assert!(!tokens_match(Some(b"secre"), b"secret"));
        assert!(!tokens_match(Some(b"secrets"), b"secret"));
        assert!(!tokens_match(None, b"secret"));
        assert!(!tokens_match(Some(b""), b""));
        assert!(!tokens_match(None, b""));
    }

    #[test]
    fn form_decoding() {
        assert_eq!(form_decode("a%20b+c%2Fd"), b"a b c/d");
        assert_eq!(form_decode("100%"), b"100%");
        assert_eq!(form_decode("%zz%4"), b"%zz%4");
        assert_eq!(form_decode("%C3%A9"), "é".as_bytes());
    }

    #[test]
    fn request_parsing() {
        let parsed = request(
            "GET /status?a=1&token=t%31&token=second#frag HTTP/1.1\r\n\
             Host: x\r\nORIGIN:  null \r\nConnection: keep-alive, Upgrade\r\nUpgrade: websocket\r\n\r\n",
        );
        assert_eq!(parsed.method, "GET");
        assert_eq!(parsed.path(), "/status");
        assert_eq!(parsed.query_param("token").as_deref(), Some(&b"t1"[..]));
        assert_eq!(parsed.query_param("a").as_deref(), Some(&b"1"[..]));
        assert_eq!(parsed.query_param("missing"), None);
        assert_eq!(parsed.header("origin"), Some("null"));
        assert!(parsed.wants_upgrade());

        let plain = request("GET /status HTTP/1.1\r\nUpgrade: websocket\r\n\r\n");
        assert!(
            !plain.wants_upgrade(),
            "Upgrade without Connection: upgrade is a plain request"
        );
        assert_eq!(plain.query_param("token"), None);

        for head in [
            "\r\n\r\n",
            "GET\r\n\r\n",
            "GET /status\r\n\r\n",
            "GET /status HTTP/1.1 extra\r\n\r\n",
            "get /status HTTP/1.1\r\n\r\n",
            "GET status HTTP/1.1\r\n\r\n",
            "GET /status SPDY/3\r\n\r\n",
            "GET /status HTTP/1.1\r\nno colon here\r\n\r\n",
            "GET /status HTTP/1.1\r\nbad name: x\r\n\r\n",
        ] {
            assert!(Request::parse(head.as_bytes()).is_none(), "{head:?}");
        }
        assert!(Request::parse(b"GET /\xff HTTP/1.1\r\n\r\n").is_none());
    }

    #[test]
    fn resources() {
        assert_eq!(Resource::of("/status"), Some(Resource::Status));
        assert_eq!(
            Resource::of("/avatars/default/0.png"),
            Some(Resource::DefaultAvatar(Some(0)))
        );
        assert_eq!(
            Resource::of("/avatars/default/5.png"),
            Some(Resource::DefaultAvatar(Some(5)))
        );
        assert_eq!(
            Resource::of("/avatars/default/12.png"),
            Some(Resource::DefaultAvatar(Some(12)))
        );
        for stem in [
            "",
            "01",
            "+1",
            "-1",
            "1e2",
            "x",
            "0x1",
            "a/0",
            " 1",
            "99999999999999999999999",
        ] {
            assert_eq!(
                Resource::of(&format!("/avatars/default/{stem}.png")),
                Some(Resource::DefaultAvatar(None)),
                "{stem:?}"
            );
        }
        for path in [
            "/",
            "/status/",
            "/avatars/default/",
            "/avatars/default/0",
            "/avatars/default/0.jpg",
            "/avatars/0.png",
            "/AVATARS/default/0.png",
        ] {
            assert_eq!(Resource::of(path), None, "{path}");
        }
    }

    #[test]
    fn non_loopback_peer_is_refused_before_anything_else() {
        let config = StatusApiConfig {
            enabled: true,
            token: SecretString::from("t"),
            port: 0,
            app: AppInfo::stable("0.0.0"),
            control: false,
            default_avatars: Arc::from([]),
        };
        let shared = Shared::new(config, Timings::default());
        let request = request("GET /status?token=t HTTP/1.1\r\n\r\n");
        let status = |peer: &str| match route(&shared, peer.parse().expect("addr"), &request) {
            Route::Respond(response) => response.status,
            Route::Upgrade { .. } => "upgrade",
        };
        assert_eq!(status("192.168.1.10:5000"), "403 Forbidden");
        assert_eq!(status("[2001:db8::1]:5000"), "403 Forbidden");
        assert_eq!(status("127.0.0.1:5000"), "200 OK");
        assert_eq!(status("[::1]:5000"), "200 OK");
        assert_eq!(status("[::ffff:127.0.0.1]:5000"), "200 OK");
    }

    #[test]
    fn disabled_is_404_before_origin_and_token() {
        // Only reachable in the moment between disabling and the listener closing, but then
        // nothing may be revealed, as in the Electron app's `authorize`.
        let config = StatusApiConfig {
            enabled: false,
            token: SecretString::from("t"),
            port: 0,
            app: AppInfo::stable("0.0.0"),
            control: false,
            default_avatars: Arc::from([]),
        };
        let shared = Shared::new(config, Timings::default());
        let peer = "127.0.0.1:5000".parse().expect("addr");
        for head in [
            "GET /status?token=t HTTP/1.1\r\n\r\n",
            "GET /status?token=wrong HTTP/1.1\r\nOrigin: https://example.com\r\n\r\n",
        ] {
            match route(&shared, peer, &request(head)) {
                Route::Respond(response) => assert_eq!(response.status, "404 Not Found"),
                Route::Upgrade { .. } => panic!("upgraded while disabled"),
            }
        }
    }
}
