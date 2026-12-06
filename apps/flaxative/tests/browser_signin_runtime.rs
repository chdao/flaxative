//! "Sign in with your browser" (#1534) through the whole runtime against the devserver: the
//! runtime opens the "browser" (a fake [`LinkOpener`] that signs in as the web app does: a
//! password login of its own, then `POST /auth/handoff/complete` with that session), polls,
//! and signs in; the token is filed in the keyring as after a login and never reaches the log.
//! A cancelled sign-in's code can no longer be approved. Nothing here opens a real browser or
//! names a real instance.

#![cfg(feature = "devserver")]

use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use flaxative::desktop_rt::LinkOpener;
use flaxative::{AppSnapshot, Config, Desktop, Handle, Runtime};
use flaxative_core::browser_signin::BrowserAction;
use flaxative_core::notif_settings::Clock;
use flaxative_core::{App, Auth, AuthError, CoreEvent, UserAction};
use flaxative_platform::{MemoryTokenStore, Paths, TokenStore};
use fluxer_api::ApiClient;
use fluxer_devserver::{DEMO_LOGIN, DEMO_PASSWORD, PASSKEY_LOGIN};
use fluxer_proto::{LoginRequest, LoginResponse, Timestamp};
use secrecy::{ExposeSecret, SecretString};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc;
use url::Url;
use uuid::Uuid;

const STEP: Duration = Duration::from_secs(30);

/// The "system browser": every address the runtime opens.
struct Browser(mpsc::UnboundedSender<Url>);

impl LinkOpener for Browser {
    fn open(&self, url: &Url) {
        let _ = self.0.send(url.clone());
    }
}

/// Everything the runtime logs while these tests run.
#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Captured {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Captured {
    type Writer = Captured;

    fn make_writer(&'a self) -> Self::Writer {
        self.clone()
    }
}

/// The log of every thread, captured once for the binary.
fn log() -> &'static Captured {
    static LOG: OnceLock<Captured> = OnceLock::new();
    LOG.get_or_init(|| {
        let log = Captured::default();
        let subscriber = tracing_subscriber::fmt()
            .with_writer(log.clone())
            .with_ansi(false)
            .with_env_filter(tracing_subscriber::EnvFilter::new(
                "trace,fluxer_devserver=off,hyper=off,hyper_util=off,h2=off,rustls=off,\
                 reqwest=off,tungstenite=off,tokio_tungstenite=off,wgpu=off,naga=off,\
                 cosmic_text=off,tower=off,axum=off",
            ))
            .finish();
        tracing::subscriber::set_global_default(subscriber).expect("one subscriber");
        log
    })
}

struct Rig {
    events: mpsc::Sender<CoreEvent>,
    applied: mpsc::Receiver<CoreEvent>,
    handle: Handle,
    opened: mpsc::UnboundedReceiver<Url>,
}

impl Rig {
    fn start(home: &Path, tokens: &Arc<MemoryTokenStore>) -> Self {
        let config = Config {
            devserver: Some("browser_signin".to_owned()),
            ..Config::default()
        };
        let (opener, opened) = mpsc::unbounded_channel();
        let (events, applied, handle) = Runtime::new(config, Paths::under(home))
            .with_token_store(Arc::clone(tokens) as Arc<dyn TokenStore>)
            .with_clock(Clock::Fixed(
                Timestamp::from_unix_millis(1_764_700_000_000).expect("a timestamp"),
            ))
            .with_desktop(
                Desktop::new().with_link_opener(Arc::new(Browser(opener)) as Arc<dyn LinkOpener>),
            )
            .start();
        Self {
            events,
            applied,
            handle,
            opened,
        }
    }

    async fn send(&self, action: UserAction) {
        self.events
            .send(CoreEvent::User(action))
            .await
            .expect("the runtime is running");
    }

    async fn wait_for(&self, what: &str, condition: impl Fn(&App) -> bool) -> AppSnapshot {
        let mut snapshots = self.handle.snapshots();
        let snapshot = tokio::time::timeout(STEP, snapshots.wait_for(|app| condition(app)))
            .await
            .unwrap_or_else(|_| {
                let app = self.handle.snapshots().borrow().clone();
                panic!(
                    "timed out waiting for: {what}; auth {:?}, browser {:?}",
                    app.session.auth, app.session.browser
                )
            })
            .unwrap_or_else(|_| panic!("the runtime stopped while waiting for: {what}"));
        AppSnapshot::clone(&snapshot)
    }

    /// The address the runtime sent the browser to.
    async fn browser_opened(&mut self) -> Url {
        tokio::time::timeout(STEP, self.opened.recv())
            .await
            .expect("the browser opened in time")
            .expect("the opener is alive")
    }
}

fn login_screen(app: &App) -> bool {
    matches!(app.session.auth, Auth::LoggedOut { .. })
        && !app.session.is_restoring()
        && app.session.instance.host_str() == Some("127.0.0.1")
}

/// The web app in the browser: signed in there as the demo user (its own session), it
/// approves `code` with `POST /auth/handoff/complete`. Returns the status and the browser's
/// session token.
async fn approve_in_browser(instance: &Url, code: &str) -> (u16, String) {
    let answer = ApiClient::new(instance.clone(), Uuid::nil())
        .login(&LoginRequest {
            login: DEMO_LOGIN.to_owned(),
            password: DEMO_PASSWORD.to_owned(),
        })
        .await
        .expect("the browser's login");
    let LoginResponse::Ok(session) = answer else {
        panic!("the demo login has no second factor");
    };
    let body = serde_json::json!({
        "code": code,
        "user_id": session.user_id.to_string(),
        "return_method": "code",
    })
    .to_string();
    let status = post(
        instance,
        "/api/v1/auth/handoff/complete",
        &session.token,
        &body,
    )
    .await;
    (status, session.token)
}

/// A bare HTTP/1.1 POST, as a browser's `fetch` sends it.
async fn post(instance: &Url, path: &str, authorization: &str, body: &str) -> u16 {
    let host = instance.host_str().expect("a host");
    let port = instance.port_or_known_default().expect("a port");
    let mut stream = tokio::net::TcpStream::connect((host, port))
        .await
        .expect("connect");
    let request = format!(
        "POST {path} HTTP/1.1\r\nHost: {host}:{port}\r\nAuthorization: {authorization}\r\n\
         Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(request.as_bytes()).await.expect("write");
    let mut answer = Vec::new();
    stream.read_to_end(&mut answer).await.expect("read");
    let answer = String::from_utf8_lossy(&answer);
    answer
        .split_whitespace()
        .nth(1)
        .and_then(|status| status.parse().ok())
        .expect("a status line")
}

#[tokio::test(flavor = "multi_thread")]
async fn the_browser_approves_and_the_app_signs_in() {
    let log = log();
    let home = tempfile::tempdir().expect("temp dir");
    let tokens = Arc::new(MemoryTokenStore::new());
    let mut rig = Rig::start(home.path(), &tokens);
    let app = rig.wait_for("the login screen", login_screen).await;
    let instance = app.session.instance.clone();

    // A passkey account is told to use the browser.
    rig.send(UserAction::SubmitLogin {
        login: PASSKEY_LOGIN.to_owned(),
        password: SecretString::from(DEMO_PASSWORD),
    })
    .await;
    rig.wait_for("the second factor this app cannot answer", |app| {
        matches!(
            app.session.auth,
            Auth::LoggedOut {
                error: Some(AuthError::SecondFactorUnsupported { .. })
            }
        )
    })
    .await;

    rig.send(UserAction::BrowserSignIn(BrowserAction::Start {
        login: Some(PASSKEY_LOGIN.to_owned()),
    }))
    .await;
    let url = rig.browser_opened().await;
    // The instance's own web app (the devserver's), its sign-in page, the code and the API.
    assert_eq!(url.origin(), instance.origin());
    assert_eq!(url.path(), "/login");
    let query: std::collections::HashMap<String, String> = url.query_pairs().into_owned().collect();
    assert_eq!(query.get("handoff").map(String::as_str), Some("1"));
    let code = query.get("code").expect("the code").clone();
    assert_eq!(
        query.get("api").map(String::as_str),
        Some(instance.origin().ascii_serialization().as_str())
    );
    let waiting = rig
        .wait_for("the code shown", |app| app.session.browser.is_waiting())
        .await;
    assert_eq!(waiting.session.browser.code.as_deref(), Some(code.as_str()));

    let (status, browser_token) = approve_in_browser(&instance, &code).await;
    assert_eq!(status, 204);
    let app = rig
        .wait_for("signed in by the browser", |app| {
            matches!(app.session.auth, Auth::LoggedIn { .. })
        })
        .await;
    let token = app
        .session
        .token()
        .expect("signed in")
        .expose_secret()
        .to_owned();
    // A session of the app's own, as the server makes one, not the browser's (#1547).
    assert!(!token.is_empty());
    assert_ne!(token, browser_token);
    // Filed under the account's user, as after a login.
    let user = app.session.user().expect("signed in").id;
    let name = format!(
        "http://{}:{}#{}",
        instance.host_str().expect("a host"),
        instance.port().expect("a port"),
        user.0
    );
    tokio::time::timeout(STEP, async {
        loop {
            if tokens
                .load(&name)
                .expect("the memory store")
                .is_some_and(|stored| stored.expose_secret() == token)
            {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("the token is filed under the user");
    rig.handle.shutdown().await;

    let text =
        String::from_utf8_lossy(&log.0.lock().unwrap_or_else(PoisonError::into_inner)).into_owned();
    assert!(!text.is_empty(), "the log was captured");
    assert!(!text.contains(&token), "the session token reached the log");
    assert!(!text.contains("devpoll"), "the poll secret reached the log");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cancelled_sign_in_cannot_be_approved() {
    let home = tempfile::tempdir().expect("temp dir");
    let tokens = Arc::new(MemoryTokenStore::new());
    let mut rig = Rig::start(home.path(), &tokens);
    let app = rig.wait_for("the login screen", login_screen).await;
    let instance = app.session.instance.clone();
    rig.send(UserAction::BrowserSignIn(BrowserAction::Start {
        login: None,
    }))
    .await;
    let url = rig.browser_opened().await;
    let code = url
        .query_pairs()
        .find(|(key, _)| key == "code")
        .expect("the code")
        .1
        .into_owned();
    rig.send(UserAction::BrowserSignIn(BrowserAction::Cancel))
        .await;
    rig.wait_for("the sign-in form", |app| {
        matches!(app.session.auth, Auth::LoggedOut { error: None })
    })
    .await;
    // The withdrawal reached the server once its answer is applied.
    tokio::time::timeout(STEP, async {
        while let Some(event) = rig.applied.recv().await {
            if matches!(
                event,
                CoreEvent::Api(flaxative_core::ApiResult::BrowserSignInCancelled)
            ) {
                return;
            }
        }
        panic!("the runtime stopped");
    })
    .await
    .expect("the code was withdrawn");
    let (status, _) = approve_in_browser(&instance, &code).await;
    assert_eq!(status, 400, "the withdrawn code was still approvable");
    rig.handle.shutdown().await;
}
