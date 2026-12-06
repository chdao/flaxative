//! The template lookup (#1533): one `GET` of a Discord server template's public document, made
//! only when the user presses "Next", as the original's desktop app does it
//! (`fork:fluxer_desktop/src/main/OtherPlatformTemplateIpc.ts`).
//!
//! - The address is the fixed [`TEMPLATE_API_BASE`] followed by a [`TemplateCode`] (ASCII
//!   letters and digits only, checked again here), so nothing the user types reaches the
//!   host or the path. `--devserver` swaps the base for its own loopback one
//!   ([`TemplateEndpoint::loopback`]), never for anything else.
//! - The request carries no account data: no token, no cookie (the client has no cookie
//!   store), no Fluxer user agent: a generic browser one ([`generic_user_agent`]), as the
//!   original sends. `Accept: application/json` is the only other header.
//! - No redirect is followed ([`reqwest::redirect::Policy::none`]): a 3xx is a failure.
//! - The body is read up to [`MAX_TEMPLATE_BYTES`]; a larger one is refused, by its
//!   `Content-Length` or as soon as the bytes pass the cap. The whole request has
//!   [`FETCH_TIMEOUT`].
//! - The HTTP layer is the [`TemplateHttp`] trait, so tests fake it and can prove that no
//!   other address is ever asked for.
//!
//! Nothing here logs the address, the code or the body.

use std::time::Duration;

use flaxative_core::template_import::TEMPLATE_API_BASE;
use fluxer_proto::models::{
    DocumentError, MAX_TEMPLATE_BYTES, TemplateCode, TemplateDocument, TemplateFetchError,
};
use futures_util::future::BoxFuture;
use url::Url;

/// How long the whole lookup may take (`FETCH_TIMEOUT_MS`).
pub const FETCH_TIMEOUT: Duration = Duration::from_secs(15);

/// The longest `Retry-After` taken from a 429, in seconds.
const RETRY_AFTER_MAX: u32 = 3600;

/// The generic browser user agent the lookup sends (`genericBrowserUserAgent`): it names no
/// application, version or account.
#[must_use]
pub fn generic_user_agent() -> &'static str {
    if cfg!(windows) {
        "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) \
         Chrome/140.0.0.0 Safari/537.36"
    } else if cfg!(target_os = "macos") {
        "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) \
         Chrome/140.0.0.0 Safari/537.36"
    } else {
        "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) \
         Chrome/140.0.0.0 Safari/537.36"
    }
}

/// Where template documents are asked for: Discord's API, or the devserver's loopback copy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TemplateEndpoint {
    base: Url,
}

impl TemplateEndpoint {
    /// `https://discord.com/api/v10/guilds/templates/`.
    ///
    /// # Panics
    ///
    /// Never: the base is a constant that parses.
    #[must_use]
    pub fn discord() -> Self {
        Self {
            base: Url::parse(TEMPLATE_API_BASE).expect("the template base parses"),
        }
    }

    /// `base` (ending with `/`) when it is an `http` URL on a loopback address (the
    /// devserver's); `None` for anything else.
    #[must_use]
    pub fn loopback(base: Url) -> Option<Self> {
        let loopback = match base.host() {
            Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
            Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
            Some(url::Host::Domain(name)) => name == "localhost",
            None => false,
        };
        (loopback
            && base.scheme() == "http"
            && base.path().ends_with('/')
            && base.query().is_none()
            && base.username().is_empty())
        .then_some(Self { base })
    }

    /// The document's address for `code`: the base and the code, nothing else.
    #[must_use]
    pub fn url(&self, code: &TemplateCode) -> Url {
        let mut url = self.base.clone();
        url.set_path(&format!("{}{}", self.base.path(), code.as_str()));
        url
    }
}

/// What the HTTP layer answered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HttpAnswer {
    pub status: u16,
    /// `Retry-After` in whole seconds, when sent.
    pub retry_after: Option<u32>,
    pub body: Vec<u8>,
}

/// Why the HTTP layer has no answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HttpFailure {
    /// No answer: offline, refused, timed out, TLS.
    Network,
    /// The body passed the cap.
    TooLarge,
}

/// One `GET`, for the template lookup only: no credentials, no cookies, no redirect
/// followed, at most `max_bytes` of body.
pub trait TemplateHttp: Send + Sync {
    fn get(
        &self,
        url: Url,
        max_bytes: usize,
    ) -> BoxFuture<'static, Result<HttpAnswer, HttpFailure>>;
}

/// The real [`TemplateHttp`]: a `reqwest` client of its own (not the API client's), with
/// the generic user agent, no redirects and [`FETCH_TIMEOUT`].
#[derive(Clone, Debug)]
pub struct ReqwestTemplateHttp {
    client: reqwest::Client,
}

impl ReqwestTemplateHttp {
    /// # Panics
    ///
    /// If the TLS backend cannot be initialised, as `reqwest::Client::new` does.
    #[must_use]
    pub fn new() -> Self {
        let client = reqwest::Client::builder()
            .user_agent(generic_user_agent())
            .redirect(reqwest::redirect::Policy::none())
            .timeout(FETCH_TIMEOUT)
            .connect_timeout(FETCH_TIMEOUT)
            .build()
            .expect("the TLS backend initialises");
        Self { client }
    }
}

impl Default for ReqwestTemplateHttp {
    fn default() -> Self {
        Self::new()
    }
}

impl TemplateHttp for ReqwestTemplateHttp {
    fn get(
        &self,
        url: Url,
        max_bytes: usize,
    ) -> BoxFuture<'static, Result<HttpAnswer, HttpFailure>> {
        let request = self
            .client
            .get(url)
            .header(reqwest::header::ACCEPT, "application/json");
        Box::pin(async move {
            let mut response = request.send().await.map_err(|_| HttpFailure::Network)?;
            let status = response.status().as_u16();
            let retry_after = response
                .headers()
                .get(reqwest::header::RETRY_AFTER)
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.trim().parse::<u32>().ok());
            if response
                .content_length()
                .is_some_and(|length| length > max_bytes as u64)
            {
                return Err(HttpFailure::TooLarge);
            }
            let mut body = Vec::new();
            while let Some(chunk) = response.chunk().await.map_err(|_| HttpFailure::Network)? {
                if body.len() + chunk.len() > max_bytes {
                    return Err(HttpFailure::TooLarge);
                }
                body.extend_from_slice(&chunk);
            }
            Ok(HttpAnswer {
                status,
                retry_after,
                body,
            })
        })
    }
}

/// Looks the template `code` up at `endpoint` through `http`: one `GET` of
/// [`TemplateEndpoint::url`], nothing else.
///
/// # Errors
///
/// See [`TemplateFetchError`]: 404 is `NotFound`, 429 `RateLimited`, any other non-2xx
/// (a redirect included) `Status`, no answer `Network`, past the cap `TooLarge`, a body
/// that is not a template document `Unreadable`.
pub async fn fetch_template(
    http: &dyn TemplateHttp,
    endpoint: &TemplateEndpoint,
    code: &TemplateCode,
) -> Result<TemplateDocument, TemplateFetchError> {
    // The code was checked when it was made; again here, before anything is sent.
    let Some(code) = TemplateCode::new(code.as_str()) else {
        return Err(TemplateFetchError::InvalidCode);
    };
    let answer = match http.get(endpoint.url(&code), MAX_TEMPLATE_BYTES).await {
        Ok(answer) => answer,
        Err(HttpFailure::Network) => return Err(TemplateFetchError::Network),
        Err(HttpFailure::TooLarge) => return Err(TemplateFetchError::TooLarge),
    };
    match answer.status {
        200..=299 => {}
        404 => return Err(TemplateFetchError::NotFound),
        429 => {
            let retry_after_secs = answer
                .retry_after
                .or_else(|| body_retry_after(&answer.body))
                .map(|secs| secs.min(RETRY_AFTER_MAX));
            return Err(TemplateFetchError::RateLimited { retry_after_secs });
        }
        status => return Err(TemplateFetchError::Status(status)),
    }
    TemplateDocument::parse(&answer.body).map_err(|error| match error {
        DocumentError::TooLarge => TemplateFetchError::TooLarge,
        DocumentError::NotJson | DocumentError::NotATemplate => TemplateFetchError::Unreadable,
    })
}

/// A 429 body's `retry_after` (seconds, maybe fractional), rounded up.
fn body_retry_after(body: &[u8]) -> Option<u32> {
    if body.len() > 4096 {
        return None;
    }
    let value: serde_json::Value = serde_json::from_slice(body).ok()?;
    let secs = value.get("retry_after")?.as_f64()?;
    (secs.is_finite() && secs >= 0.0).then(|| secs.ceil().min(f64::from(RETRY_AFTER_MAX)) as u32)
}
