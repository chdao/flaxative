//! Fluxer companion status API stub on 127.0.0.1:21863
//!
//! A loopback-only HTTP/WebSocket server that tells companion apps (stream decks, overlays)
//! what the local user's voice status is. It is a port of `fluxer_desktop/src/main/StatusApi.ts`
//! from the Electron fork and speaks the same protocol.
//!
//! See `README.md` in this crate for what it does, how to use it and what it depends on.

mod payload;
mod server;
mod ws;

use std::fmt;
use std::io;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use bytes::Bytes;
pub use flaxative_core::shell::companion::CompanionOp;
use secrecy::SecretString;
use serde::Serialize;
use tokio::runtime::Handle;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

pub use payload::{
    STATUS_API_PROTOCOL_VERSION, VoiceStatusChannel, VoiceStatusConnectionState,
    VoiceStatusParticipant, VoiceStatusPayload,
};
use server::{Shared, Timings};

/// Port of the stable channel (canary and development use 21864 and 21865 in the Electron app).
pub const DEFAULT_PORT: u16 = 21863;
/// The only path the server answers on, for both the one-shot GET and the WebSocket upgrade.
pub const STATUS_API_PATH: &str = "/status";
/// WebSocket clients connected at once; further upgrades get `503`.
pub const MAX_CLIENTS: usize = 16;
/// Default avatar `n` is served at `{DEFAULT_AVATARS_PATH}{n}.png` (Desktop shell spec §11).
pub const DEFAULT_AVATARS_PATH: &str = "/avatars/default/";
/// Control ops one WebSocket client may send per second; more are dropped.
pub const MAX_OPS_PER_SECOND: usize = 10;

/// The `app` object of the `hello` message.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AppInfo {
    /// Application version, e.g. `0.1.0`.
    pub version: String,
    /// Build channel: `stable`, `canary` or `development`.
    pub channel: String,
    /// Platform name as Node's `process.platform` spells it: `linux`, `win32`, `darwin`.
    pub platform: String,
}

impl AppInfo {
    /// `channel: "stable"` on the platform this binary was built for.
    pub fn stable(version: impl Into<String>) -> Self {
        Self {
            version: version.into(),
            channel: "stable".to_owned(),
            platform: node_platform().to_owned(),
        }
    }
}

/// The current OS under the name the Electron app reports (`process.platform`).
fn node_platform() -> &'static str {
    match std::env::consts::OS {
        "windows" => "win32",
        "macos" => "darwin",
        other => other,
    }
}

/// What [`StatusApi::start`] needs. `Debug` redacts the token and counts the images.
#[derive(Clone)]
pub struct StatusApiConfig {
    /// The "Companion apps" setting. While `false` every request is answered `404`.
    pub enabled: bool,
    /// Shared secret every client presents as `?token=`.
    pub token: SecretString,
    /// TCP port on `127.0.0.1`; [`DEFAULT_PORT`] in production, `0` picks a free one (tests).
    pub port: u16,
    /// Reported in the `hello` message.
    pub app: AppInfo,
    /// "Let companion apps control your voice" (Desktop shell spec §11, off by default): the
    /// `hello` announces `"capabilities":["control"]` and the control ops reach
    /// [`StatusApi::take_ops`]; while `false` they are ignored.
    pub control: bool,
    /// The client's bundled default avatars, PNG bytes by index, served at
    /// `/avatars/default/<index>.png`. The crate reads no files; empty serves none.
    pub default_avatars: Arc<[Bytes]>,
}

impl fmt::Debug for StatusApiConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StatusApiConfig")
            .field("enabled", &self.enabled)
            .field("token", &self.token)
            .field("port", &self.port)
            .field("app", &self.app)
            .field("control", &self.control)
            .field("default_avatars", &self.default_avatars.len())
            .finish()
    }
}

impl StatusApiConfig {
    /// A config on [`DEFAULT_PORT`], control off and no default avatars.
    pub fn new(enabled: bool, token: SecretString, app: AppInfo) -> Self {
        Self {
            enabled,
            token,
            port: DEFAULT_PORT,
            app,
            control: false,
            default_avatars: Arc::from([]),
        }
    }
}

/// Handle to the running status server. Dropping it stops the server.
pub struct StatusApi {
    shared: Arc<Shared>,
    binder: Arc<Binder>,
}

impl StatusApi {
    /// Serves on `127.0.0.1:{port}` in the background on the current Tokio runtime while the
    /// API is enabled.
    ///
    /// Never fails. Like the Electron app, the port is only held while the API is enabled. If
    /// it is taken (typically by the Electron app itself), the problem is logged once and
    /// binding is retried every 5 s until it succeeds, the API is disabled or the handle is
    /// stopped; meanwhile [`local_addr`](Self::local_addr) returns `None`. The handle still
    /// accepts `publish`/`set_token` so callers need no special case.
    pub fn start(config: StatusApiConfig) -> StatusApi {
        Self::start_with(config, Timings::default())
    }

    pub(crate) fn start_with(config: StatusApiConfig, timings: Timings) -> StatusApi {
        let port = config.port;
        let shared = Arc::new(Shared::new(config, timings));
        let runtime = Handle::try_current().ok();
        if runtime.is_none() {
            tracing::warn!("status API cannot start: no Tokio runtime");
        }
        let binder = Arc::new(Binder {
            shared: Arc::clone(&shared),
            port,
            retry: timings.bind_retry,
            runtime,
            state: Mutex::new(BindState::default()),
        });
        binder.reconcile();
        StatusApi { shared, binder }
    }

    /// The address the server listens on, or `None` while it is disabled, stopped or waiting
    /// for its port.
    pub fn local_addr(&self) -> Option<SocketAddr> {
        self.binder
            .state()
            .listening
            .as_ref()
            .map(|listening| listening.addr)
    }

    /// Sets the current voice status (`None`: nothing to report). WebSocket clients are pushed
    /// a `voice_status` message only when the status' JSON differs from the previous one.
    pub fn publish(&self, status: Option<VoiceStatusPayload>) {
        self.shared.publish(status);
    }

    /// Applies "Let companion apps control your voice". A change disconnects every client, so
    /// each reconnects and reads the new `capabilities` in its `hello`; while off, control ops
    /// are ignored.
    pub fn set_control(&self, control: bool) {
        self.shared.set_control(control);
    }

    /// The control ops companion apps send while control is on, at most
    /// [`MAX_OPS_PER_SECOND`] per client, in the order each client sent them. Handed out once
    /// (`None` afterwards); ops that find the channel full (nobody reading) are dropped. The
    /// runtime turns each into an action with `flaxative_core::shell::companion::companion_action`.
    pub fn take_ops(&self) -> Option<mpsc::Receiver<CompanionOp>> {
        self.shared.take_ops()
    }

    /// Why the API is not listening although it is enabled: the last bind error (typically
    /// [`io::ErrorKind::AddrInUse`], another program holds the port) while it retries, `None`
    /// while it listens, is disabled or stopped. Behind the settings' port warning.
    pub fn bind_error(&self) -> Option<io::ErrorKind> {
        let state = self.binder.state();
        state.failing.filter(|_| state.listening.is_none())
    }

    /// Replaces the token. Clients that authenticated with the old one are disconnected so a
    /// rotation takes effect immediately rather than on their next reconnect.
    pub fn set_token(&self, token: SecretString) {
        self.shared.set_token(token);
    }

    /// Applies the "Companion apps" toggle. Enabling binds the port at once (or starts
    /// retrying if it is taken); disabling disconnects every client and releases the port.
    pub fn set_enabled(&self, enabled: bool) {
        self.shared.set_enabled(enabled);
        self.binder.reconcile();
    }

    /// Disconnects every client, closes the listener and ends any bind retries. Idempotent;
    /// the handle stays usable but nothing listens any more.
    pub fn stop(&self) {
        self.shared.stop();
        self.binder.reconcile();
    }
}

impl Drop for StatusApi {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Owns the listener: holds the port while [`Shared::wants_listener`], and retries a taken
/// port on a timer until it is free.
struct Binder {
    shared: Arc<Shared>,
    port: u16,
    retry: Duration,
    runtime: Option<Handle>,
    state: Mutex<BindState>,
}

#[derive(Default)]
struct BindState {
    listening: Option<Listening>,
    retry_task: Option<JoinHandle<()>>,
    /// The bind error last logged; a port that stays taken is reported once, not per attempt.
    failing: Option<io::ErrorKind>,
}

struct Listening {
    addr: SocketAddr,
    accept_task: JoinHandle<()>,
}

impl Binder {
    fn state(&self) -> MutexGuard<'_, BindState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Brings the listener in line with the enabled/stopped state.
    fn reconcile(self: &Arc<Self>) {
        let mut state = self.state();
        if !self.shared.wants_listener() {
            if let Some(task) = state.retry_task.take() {
                task.abort();
                tracing::debug!("status API no longer waiting for port {}", self.port);
            }
            if let Some(listening) = state.listening.take() {
                listening.accept_task.abort();
                tracing::info!("status API closed ws://{}{STATUS_API_PATH}", listening.addr);
            }
            state.failing = None;
            return;
        }
        if state.listening.is_some() {
            return;
        }
        let Some(runtime) = self.runtime.clone() else {
            return;
        };
        if self.try_bind(&mut state, &runtime) {
            if let Some(task) = state.retry_task.take() {
                task.abort();
            }
        } else if state.retry_task.is_none() {
            let binder = Arc::downgrade(self);
            state.retry_task = Some(runtime.spawn(retry_bind(binder, self.retry)));
        }
    }

    /// One bind attempt; logs only when the outcome differs from the last one logged.
    fn try_bind(&self, state: &mut BindState, runtime: &Handle) -> bool {
        let port = self.port;
        match server::spawn(Arc::clone(&self.shared), port, runtime) {
            Ok((addr, accept_task)) => {
                tracing::info!("status API listening on ws://{addr}{STATUS_API_PATH}");
                state.failing = None;
                state.listening = Some(Listening { addr, accept_task });
                true
            }
            Err(err) => {
                if state.failing != Some(err.kind()) {
                    tracing::warn!(
                        "status API could not listen on 127.0.0.1:{port}: {err}; \
                         retrying every {:?} while companion apps are enabled",
                        self.retry
                    );
                    state.failing = Some(err.kind());
                } else {
                    tracing::trace!("status API port {port} still unavailable: {err}");
                }
                false
            }
        }
    }
}

/// Retries binding every `interval` until it succeeds or the API no longer wants a listener.
/// Holds only a weak reference, so a dropped handle ends it too.
async fn retry_bind(binder: Weak<Binder>, interval: Duration) {
    loop {
        tokio::time::sleep(interval).await;
        let Some(binder) = binder.upgrade() else {
            return;
        };
        let Some(runtime) = binder.runtime.clone() else {
            return;
        };
        let mut state = binder.state();
        if !binder.shared.wants_listener() || state.listening.is_some() {
            state.retry_task = None;
            return;
        }
        if binder.try_bind(&mut state, &runtime) {
            // Detach rather than abort our own handle; this task ends right here.
            state.retry_task = None;
            return;
        }
    }
}

impl fmt::Debug for StatusApi {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StatusApi")
            .field("local_addr", &self.local_addr())
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpStream;

    use super::*;

    const TOKEN: &str = "rebind-token-0123456789";
    const RETRY: Duration = Duration::from_millis(50);
    const WAIT: Duration = Duration::from_secs(5);

    fn start(enabled: bool, port: u16) -> StatusApi {
        let config = StatusApiConfig {
            enabled,
            token: SecretString::from(TOKEN),
            port,
            app: AppInfo::stable("0.0.0"),
            control: false,
            default_avatars: Arc::from([]),
        };
        StatusApi::start_with(
            config,
            Timings {
                bind_retry: RETRY,
                ..Timings::default()
            },
        )
    }

    /// Takes a free loopback port and keeps it, as another program would.
    fn hold_port() -> (std::net::TcpListener, u16) {
        let holder = std::net::TcpListener::bind("127.0.0.1:0").expect("bind holder");
        let port = holder.local_addr().expect("holder addr").port();
        (holder, port)
    }

    fn port_is_free(port: u16) -> bool {
        std::net::TcpListener::bind(("127.0.0.1", port)).is_ok()
    }

    async fn wait_for_addr(api: &StatusApi) -> SocketAddr {
        let deadline = tokio::time::Instant::now() + WAIT;
        loop {
            if let Some(addr) = api.local_addr() {
                return addr;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "status API did not bind within {WAIT:?}"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    async fn get_status(addr: SocketAddr) -> String {
        let mut stream = TcpStream::connect(addr).await.expect("connect");
        let head = format!("GET /status?token={TOKEN} HTTP/1.1\r\nHost: {addr}\r\n\r\n");
        stream.write_all(head.as_bytes()).await.expect("write");
        let mut response = String::new();
        tokio::time::timeout(WAIT, stream.read_to_string(&mut response))
            .await
            .expect("response in time")
            .expect("read");
        response
    }

    #[tokio::test]
    async fn binds_once_the_port_is_released() {
        let (holder, port) = hold_port();
        let api = start(true, port);
        assert_eq!(api.local_addr(), None, "port is taken");

        drop(holder);
        let addr = wait_for_addr(&api).await;
        assert_eq!(addr.port(), port);
        let response = get_status(addr).await;
        assert!(response.starts_with("HTTP/1.1 200 OK\r\n"), "{response}");
        assert!(response.contains(r#""type":"hello""#), "{response}");
    }

    #[tokio::test]
    async fn disabling_stops_the_retries() {
        let (holder, port) = hold_port();
        let api = start(true, port);
        assert_eq!(api.local_addr(), None);
        api.set_enabled(false);
        drop(holder);
        tokio::time::sleep(RETRY * 6).await;
        assert_eq!(api.local_addr(), None);
        assert!(port_is_free(port), "a disabled API must not take the port");

        // Turning it back on binds straight away.
        api.set_enabled(true);
        assert_eq!(api.local_addr().map(|addr| addr.port()), Some(port));
    }

    #[tokio::test]
    async fn stop_ends_the_retries() {
        let (holder, port) = hold_port();
        let api = start(true, port);
        api.stop();
        drop(holder);
        tokio::time::sleep(RETRY * 6).await;
        assert_eq!(api.local_addr(), None);
        assert!(port_is_free(port), "a stopped API must not take the port");
    }

    #[tokio::test]
    async fn listens_only_while_enabled() {
        let (holder, port) = hold_port();
        drop(holder);
        let api = start(false, port);
        assert_eq!(api.local_addr(), None, "disabled: no listener");
        assert!(port_is_free(port), "disabled: the port stays free");

        api.set_enabled(true);
        let addr = api.local_addr().expect("enabled: listening at once");
        assert_eq!(addr.port(), port);
        assert!(get_status(addr).await.starts_with("HTTP/1.1 200 OK\r\n"));

        api.set_enabled(false);
        assert_eq!(api.local_addr(), None);
        let deadline = tokio::time::Instant::now() + WAIT;
        while !port_is_free(port) {
            assert!(tokio::time::Instant::now() < deadline, "port not released");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    #[test]
    fn production_retry_interval_is_five_seconds() {
        assert_eq!(Timings::default().bind_retry, Duration::from_secs(5));
    }
}
