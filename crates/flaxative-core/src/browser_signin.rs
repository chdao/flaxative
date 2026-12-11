//! "Sign in with your browser" (#1534; spec `2026-12-02-fluxer-native-browser-signin-design.md`).
//!
//! The original desktop app's browser hand-off with the `code` return method
//! (`fluxer_desktop/src/main/BrowserHandoff.ts`,
//! `fluxer_app/src/features/auth/flow/browser_handoff/useBrowserLoginHandoff.ts`):
//!
//! ```text
//! LoggedOut --Start--> (Discovering) --> Browser [starting: POST /auth/handoff/initiate]
//!     ^                                     |
//!     |                                     +--answer--> OpenUrl(web app /login?handoff=1&code=…&api=…)
//!     |                                     |            Browser [waiting: code shown]
//!     |                                     |               | every 2 s: POST /auth/handoff/{code}/status
//!     +--- denied / expired / 5 min / Cancel / refused      +--completed--> LoggedIn (as a login)
//! ```
//!
//! Nothing comes back through a URL scheme or a local port: the session is collected by polling
//! with the poll secret, which never leaves the session but in the bodies sent to the account's
//! own instance. The hand-off belongs to the [`Session`](crate::Session) that started it, so to
//! that account and its instance; an answer for another code, or in another state, is dropped.

use std::fmt;
use std::time::Duration;

use flaxative_i18n::tf;
use fluxer_proto::models::{format_handoff_code, parse_handoff_code};
use fluxer_proto::{AuthToken, Endpoints, HandoffInitiateResponse, HandoffStatusResponse};
use secrecy::SecretString;
use url::Url;

use crate::error::CoreError;
use crate::ids::{EffectId, TimerId};

/// The wait between two polls (`BROWSER_LOGIN_HANDOFF_POLL_INTERVAL_MS`).
pub const POLL_EVERY: Duration = Duration::from_secs(2);
/// How long a hand-off lives on the server (`DesktopHandoffService.ts`: 5 minutes); the client
/// stops waiting after as long on its own clock.
pub const LIFETIME: Duration = Duration::from_secs(5 * 60);
/// Polls that may fail in a row before the client stops and offers "Try again"
/// (`MAX_HANDOFF_POLL_ERRORS`).
pub const MAX_POLL_FAILURES: u32 = 3;
/// The longest token accepted from the server (`HANDOFF_TOKEN_MAX_LENGTH`).
const TOKEN_MAX: usize = 4096;
/// The longest poll secret accepted (`HANDOFF_POLL_SECRET_PATTERN`: 1 to 256 base64url
/// characters).
const SECRET_MAX: usize = 256;

/// What the login screen asks of the browser sign-in.
#[derive(Clone, PartialEq, Eq)]
pub enum BrowserAction {
    /// "Sign in with your browser". `login` is what the login field holds, passed to the web
    /// app only as the account it should prefill (it warns when another account is chosen).
    Start { login: Option<String> },
    /// "Open browser again": the same address, the same code.
    OpenAgain,
    /// "Try again" after the client stopped checking (no network): the same code, while it
    /// lives.
    Retry,
    /// "Cancel": the code is withdrawn on the server and the sign-in form shows again.
    Cancel,
    /// As `Cancel`, because another account's browser sign-in was started (one at a time):
    /// the form says so. Sent by the client, never by the screen.
    Superseded,
}

impl fmt::Debug for BrowserAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Start { login } => f
                .debug_struct("Start")
                .field("login", &login.as_ref().map(|_| "<set>"))
                .finish(),
            Self::OpenAgain => f.write_str("OpenAgain"),
            Self::Retry => f.write_str("Retry"),
            Self::Cancel => f.write_str("Cancel"),
            Self::Superseded => f.write_str("Superseded"),
        }
    }
}

/// Why a browser sign-in ended without a session. The login screen words it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BrowserFailure {
    /// The instance has no browser sign-in (404/405 on its routes).
    Unavailable,
    /// The instance names no web app this client may open (none, not `http(s)`, or plain
    /// `http` for an `https` instance).
    NoWebApp,
    /// The instance's browser sign-in hands the session to anyone who knows the code (no poll
    /// secret: a server before 2026-09-02); refused.
    Outdated,
    /// The sign-in was declined in the browser.
    Denied,
    /// The code expired, or was withdrawn, before the browser approved it.
    Expired,
    /// Too many attempts; the server asked to wait this long.
    TooManyAttempts { retry_after: Option<Duration> },
    /// An answer the client could not use (a code or token of the wrong shape).
    BadAnswer,
    /// The instance could not be reached to start the sign-in.
    Network(String),
    /// The instance refused, with its message.
    Refused(String),
    /// The instance's discovery names its API on another origin (`host`, as written) than
    /// the one this client sends its requests to (the instance's): it cannot tell the browser
    /// which instance it signs in to without trusting that other origin, so it does not
    /// start. A self-hosted layout with the API on a separate host is refused too.
    ForeignApi { api: String },
    /// The web app is on another origin (`host`) whose own discovery could not be read, or
    /// names another instance's API than this one.
    UnconfirmedWebApp { host: String },
    /// Cancelled because a browser sign-in was started on another account (the client runs
    /// one at a time).
    Superseded,
}

/// Whether `a` and `b` are one instance: the same origin, or two of the official instance's
/// aliases of one release channel (`OFFICIAL_CLIENT_API_HOST_CHANNELS`,
/// `packages/instance_bootstrap/src/OfficialInstance.ts`: `fluxer.com` and `web.fluxer.app`
/// are the stable instance, `canary.fluxer.com` and `web.canary.fluxer.app` the canary), over
/// `https` on the default port only.
#[must_use]
pub fn same_instance(a: &url::Origin, b: &url::Origin) -> bool {
    a == b || matches!((official_channel(a), official_channel(b)), (Some(x), Some(y)) if x == y)
}

/// The release channel of an official instance's origin, if it is one.
fn official_channel(origin: &url::Origin) -> Option<&'static str> {
    let url::Origin::Tuple(scheme, url::Host::Domain(host), port) = origin else {
        return None;
    };
    if scheme != "https" || *port != 443 {
        return None;
    }
    match host.as_str() {
        "fluxer.com" | "web.fluxer.app" => Some("stable"),
        "canary.fluxer.com" | "web.canary.fluxer.app" => Some("canary"),
        _ => None,
    }
}

/// Where this client's hand-off requests go and what the browser is told: the instance's
/// origin (`ApiClient` sends every request to `{instance}/api/v1`), once discovery's API is
/// that instance; else why not.
pub(crate) fn request_origin(
    instance: &Url,
    endpoints: &Endpoints,
) -> Result<url::Origin, BrowserFailure> {
    let ours = instance.origin();
    let api = Url::parse(endpoints.api.trim())
        .ok()
        .filter(|api| api.has_host() && api.username().is_empty() && api.password().is_none());
    match api {
        Some(api) if same_instance(&ours, &api.origin()) => Ok(ours),
        _ => Err(BrowserFailure::ForeignApi {
            api: bounded(endpoints.api.trim(), 120),
        }),
    }
}

/// Whether the web app `page` needs its own discovery to confirm it is this instance's: it is
/// on another origin than the instance's and not one of its official aliases.
pub(crate) fn needs_confirmation(instance: &Url, page: &Url) -> Option<Url> {
    let origin = page.origin();
    if same_instance(&instance.origin(), &origin) {
        return None;
    }
    Url::parse(&origin.ascii_serialization()).ok()
}

/// The longest server-supplied text the card shows (a refusal, why polling stopped, the web
/// address), in characters.
pub const TEXT_MAX: usize = 200;
/// The longest host the card names, in characters.
pub const HOST_MAX: usize = 80;

/// `text` cut to at most `max` characters, with an ellipsis when cut.
#[must_use]
pub fn bounded(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        text.to_owned()
    } else {
        let mut cut: String = text.chars().take(max).collect();
        cut.push('…');
        cut
    }
}

/// The browser sign-in of a session: while [`Auth::Browser`](crate::Auth::Browser), the code
/// the browser must show and where to type it; nothing otherwise. Its `Debug` leaves the poll
/// secret out.
#[derive(Clone, Default)]
pub struct BrowserSignIn {
    /// The code as people read it (`ABCDEF-GHJKMN`), once the instance gave one.
    pub code: Option<String>,
    /// Where the code can be typed if no browser opened: the web app's sign-in page without
    /// the code (`web.fluxer.app/login?handoff=1`).
    pub web_address: Option<String>,
    /// Why the client stopped checking (polls failed in a row); "Try again" resumes.
    pub stalled: Option<String>,
    /// The host of the web app the browser is sent to: where the person signs in.
    pub web_host: Option<String>,
    /// The web app's origin being confirmed by its own discovery, before the start.
    pub(crate) confirming: Option<Url>,
    /// The serial of this attempt's start request, once sent.
    pub(crate) start_serial: Option<u64>,
    /// The code as the server reads it.
    normalized: Option<String>,
    /// Collects the session; sent only in poll and cancel bodies.
    secret: Option<SecretString>,
    /// The address the browser is sent to.
    url: Option<Url>,
    /// The login typed, for the web app's prefill.
    login: Option<String>,
    /// Discovery runs first; the hand-off starts once it answers.
    pub(crate) pending_start: bool,
    poll_timer: Option<TimerId>,
    deadline: Option<TimerId>,
    poll_in_flight: Option<EffectId>,
    failures: u32,
}

impl fmt::Debug for BrowserSignIn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BrowserSignIn")
            .field("code", &self.code)
            .field("web_address", &self.web_address)
            .field("stalled", &self.stalled)
            .field("secret", &self.secret.as_ref().map(|_| "<redacted>"))
            .field("pending_start", &self.pending_start)
            .field("polling", &self.poll_in_flight.is_some())
            .field("failures", &self.failures)
            .finish_non_exhaustive()
    }
}

/// What a status answer means for the session.
pub(crate) enum Outcome {
    /// Keep waiting (poll again).
    Pending,
    /// The session is ready.
    Completed(Box<AuthToken>),
    /// The sign-in ended.
    Failed(BrowserFailure),
}

impl BrowserSignIn {
    /// A new attempt, remembering the login to prefill.
    pub(crate) fn starting(login: Option<String>) -> Self {
        Self {
            login: login.filter(|login| !login.trim().is_empty()),
            ..Self::default()
        }
    }

    /// Whether the instance has given a code and the browser was sent to it.
    #[must_use]
    pub fn is_waiting(&self) -> bool {
        self.code.is_some()
    }

    /// The address the browser was sent to, for "Open browser again".
    pub(crate) fn url(&self) -> Option<&Url> {
        self.url.as_ref()
    }

    pub(crate) fn owns_timer(&self, id: TimerId) -> bool {
        self.poll_timer == Some(id) || self.deadline == Some(id)
    }

    pub(crate) fn is_deadline(&self, id: TimerId) -> bool {
        self.deadline == Some(id)
    }

    pub(crate) fn take_poll_timer(&mut self, id: TimerId) -> bool {
        if self.poll_timer == Some(id) {
            self.poll_timer = None;
            true
        } else {
            false
        }
    }

    pub(crate) fn owns_poll(&self, id: EffectId) -> bool {
        self.poll_in_flight == Some(id)
    }

    /// The code and secret a poll or a cancel is sent with.
    pub(crate) fn credentials(&self) -> Option<(String, SecretString)> {
        Some((self.normalized.clone()?, self.secret.clone()?))
    }

    /// Whether a status answer for `code` is the one this hand-off waits for.
    pub(crate) fn awaits(&self, code: &str) -> bool {
        self.poll_in_flight.is_some()
            && self.normalized.is_some()
            && parse_handoff_code(code).as_deref() == self.normalized.as_deref()
    }

    pub(crate) fn sent_poll(&mut self, id: EffectId) {
        self.poll_in_flight = Some(id);
    }

    pub(crate) fn answered(&mut self) {
        self.poll_in_flight = None;
        self.failures = 0;
    }

    pub(crate) fn set_poll_timer(&mut self, id: TimerId) {
        self.poll_timer = Some(id);
    }

    pub(crate) fn set_deadline(&mut self, id: TimerId) {
        self.deadline = Some(id);
    }

    /// A poll failed on the way: whether the client keeps polling (else it shows `stalled`).
    pub(crate) fn poll_failed(&mut self, error: &CoreError) -> bool {
        self.poll_in_flight = None;
        self.failures = self.failures.saturating_add(1);
        if self.failures >= MAX_POLL_FAILURES {
            self.stalled = Some(bounded(
                &match error {
                    CoreError::Network(detail) => {
                        tf!("Could not reach the instance: {detail}", detail = detail)
                    }
                    other => other.to_string(),
                },
                TEXT_MAX,
            ));
            false
        } else {
            true
        }
    }

    /// "Try again": polling resumes.
    pub(crate) fn resume(&mut self) {
        self.stalled = None;
        self.failures = 0;
    }

    /// Takes the initiate answer: the code, the secret and the address the browser is sent
    /// to, or why the answer cannot be used. `instance` is the session's instance,
    /// `endpoints` its discovery, `username_sign_in` how people sign in there.
    pub(crate) fn begin(
        &mut self,
        answer: &HandoffInitiateResponse,
        instance: &Url,
        endpoints: &Endpoints,
        username_sign_in: bool,
    ) -> Result<(), BrowserFailure> {
        let code = parse_handoff_code(&answer.code).ok_or(BrowserFailure::BadAnswer)?;
        let secret = answer
            .poll_secret
            .as_deref()
            .ok_or(BrowserFailure::Outdated)?;
        if !sound_secret(secret) {
            return Err(BrowserFailure::BadAnswer);
        }
        // This client sends no return link: a server answering otherwise is not following
        // its own contract.
        if answer
            .return_method
            .as_deref()
            .is_some_and(|method| method != "code")
        {
            return Err(BrowserFailure::BadAnswer);
        }
        let page = sign_in_page(instance, endpoints)?;
        // The origin the requests go to, never discovery's word alone: the web app binds the
        // approval to this origin, so a code another instance issued cannot be approved there
        // on behalf of this one.
        let api = request_origin(instance, endpoints)?;
        let shown = format_handoff_code(&code);
        let mut url = page.clone();
        {
            let mut query = url.query_pairs_mut();
            query.append_pair("handoff", "1");
            query.append_pair("code", &shown);
            query.append_pair("api", &api.ascii_serialization());
            if let Some(login) = &self.login {
                let field = if username_sign_in { "login" } else { "email" };
                query.append_pair(field, login.trim());
            }
        }
        self.web_address = Some(bounded(&web_address(&page), TEXT_MAX));
        self.web_host = Some(bounded(page.host_str().unwrap_or_default(), HOST_MAX));
        self.code = Some(shown);
        self.normalized = Some(code);
        self.secret = Some(SecretString::from(secret.to_owned()));
        self.url = Some(url);
        Ok(())
    }
}

/// A poll secret of the server's shape (`HANDOFF_POLL_SECRET_PATTERN`).
fn sound_secret(secret: &str) -> bool {
    !secret.is_empty()
        && secret.len() <= SECRET_MAX
        && secret
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

/// The code and secret of an initiate answer the client will not use, when they can still
/// withdraw it (`DELETE`): both of the server's shape.
pub(crate) fn withdrawable(answer: &HandoffInitiateResponse) -> Option<(String, SecretString)> {
    let code = parse_handoff_code(&answer.code)?;
    let secret = answer
        .poll_secret
        .as_deref()
        .filter(|secret| sound_secret(secret))?;
    Some((code, SecretString::from(secret.to_owned())))
}

/// `{web app}/login` of the instance's own discovery, when this client may open it: an
/// `http(s)` URL with a host, and `https` whenever the instance is.
pub(crate) fn sign_in_page(instance: &Url, endpoints: &Endpoints) -> Result<Url, BrowserFailure> {
    let mut webapp = Url::parse(endpoints.webapp.trim()).map_err(|_| BrowserFailure::NoWebApp)?;
    let allowed = match webapp.scheme() {
        "https" => true,
        "http" => instance.scheme() == "http",
        _ => false,
    };
    if !allowed
        || !webapp.has_host()
        || !webapp.username().is_empty()
        || webapp.password().is_some()
    {
        return Err(BrowserFailure::NoWebApp);
    }
    webapp.set_query(None);
    webapp.set_fragment(None);
    let base = webapp.as_str().trim_end_matches('/').to_owned();
    Url::parse(&format!("{base}/login")).map_err(|_| BrowserFailure::NoWebApp)
}

/// The sign-in page as people type it: host, port and path, then `?handoff=1`.
fn web_address(page: &Url) -> String {
    let host = page.host_str().unwrap_or_default();
    let port = page
        .port()
        .map(|port| format!(":{port}"))
        .unwrap_or_default();
    format!("{host}{port}{}?handoff=1", page.path())
}

/// What the status answer `answer` means.
pub(crate) fn outcome(answer: &HandoffStatusResponse) -> Outcome {
    match answer.status.as_str() {
        "completed" => completed_token(answer)
            .map_or(Outcome::Failed(BrowserFailure::BadAnswer), |token| {
                Outcome::Completed(Box::new(token))
            }),
        "denied" => Outcome::Failed(BrowserFailure::Denied),
        "expired" => Outcome::Failed(BrowserFailure::Expired),
        // `pending`, and any status a later server may add.
        _ => Outcome::Pending,
    }
}

/// The session of a completed answer, when it is sound: a token of sane length in printable
/// ASCII, a user, and `user_id` (when sent) that user's id.
pub(crate) fn completed_token(answer: &HandoffStatusResponse) -> Option<AuthToken> {
    if answer.status != "completed" {
        return None;
    }
    let token = answer.token.as_deref()?;
    let sound = !token.is_empty()
        && token.len() <= TOKEN_MAX
        && token.bytes().all(|byte| byte.is_ascii_graphic());
    let user = answer.user.clone()?;
    if !sound || answer.user_id.is_some_and(|id| id != user.id) {
        return None;
    }
    Some(AuthToken {
        token: token.to_owned(),
        user_id: user.id,
        user,
    })
}

/// How a failed initiate maps to a [`BrowserFailure`].
pub(crate) fn start_failure(error: &CoreError) -> BrowserFailure {
    match error {
        CoreError::Http {
            status: 404 | 405, ..
        } => BrowserFailure::Unavailable,
        CoreError::RateLimited { retry_after } => BrowserFailure::TooManyAttempts {
            retry_after: Some(*retry_after),
        },
        CoreError::Http {
            code: Some(code), ..
        } if code == "HANDOFF_ATTEMPTS_EXCEEDED" => {
            BrowserFailure::TooManyAttempts { retry_after: None }
        }
        CoreError::Network(detail) => BrowserFailure::Network(bounded(detail, TEXT_MAX)),
        CoreError::Decode(_) => BrowserFailure::BadAnswer,
        CoreError::Http { message, .. } => BrowserFailure::Refused(bounded(message, TEXT_MAX)),
        other => BrowserFailure::Refused(bounded(&other.to_string(), TEXT_MAX)),
    }
}

/// A failed poll that ends the sign-in (`Some`), or one that is retried (`None`: no
/// network, a server error, a plain rate limit).
pub(crate) fn poll_failure(error: &CoreError) -> Option<BrowserFailure> {
    match error {
        CoreError::Http {
            status: 404 | 405, ..
        } => Some(BrowserFailure::Unavailable),
        CoreError::Http {
            code: Some(code), ..
        } if code == "INVALID_HANDOFF_CODE"
            || code == "HANDOFF_CODE_EXPIRED"
            || code == "HANDOFF_CODE_ALREADY_USED" =>
        {
            Some(BrowserFailure::Expired)
        }
        CoreError::Http {
            code: Some(code), ..
        } if code == "HANDOFF_ATTEMPTS_EXCEEDED" => {
            Some(BrowserFailure::TooManyAttempts { retry_after: None })
        }
        CoreError::Http {
            status, message, ..
        } if (400..500).contains(status) && *status != 429 => {
            Some(BrowserFailure::Refused(bounded(message, TEXT_MAX)))
        }
        CoreError::Unauthorized => Some(BrowserFailure::Refused(bounded(
            &error.to_string(),
            TEXT_MAX,
        ))),
        _ => None,
    }
}

/// How long to wait before the next poll after `error` (a rate limit's own wait, at least
/// [`POLL_EVERY`]).
pub(crate) fn wait_after(error: &CoreError) -> Duration {
    match error {
        CoreError::RateLimited { retry_after } => (*retry_after).max(POLL_EVERY),
        _ => POLL_EVERY,
    }
}
