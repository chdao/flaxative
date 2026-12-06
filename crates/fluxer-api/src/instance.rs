//! Instance discovery.

use fluxer_proto::WellKnown;
use reqwest::Method;

use crate::client::{ApiClient, Retry};
use crate::error::Result;

/// The largest web app confirmation answer read (`web_app_api`): a discovery document is a
/// few KiB; anything larger is refused without reading on.
pub const WEB_APP_DISCOVERY_MAX_BYTES: usize = 64 * 1024;
/// The largest instance discovery answer read (`ApiClient::discover`). Larger than the web
/// app's: the instance's own document carries its `app_public` (branding, legal links) and
/// limits, whose live size is not known here.
pub const DISCOVERY_MAX_BYTES: usize = 1024 * 1024;

impl ApiClient {
    /// `GET {instance}/api/.well-known/fluxer`: the instance's endpoints (API, gateway,
    /// media, CDN). Needs no token and is outside the versioned API.
    pub async fn discover(&self) -> Result<WellKnown> {
        let request = self.request(Method::GET, self.instance_url("/api/.well-known/fluxer"));
        self.execute_json_limited(request, Retry::Once, DISCOVERY_MAX_BYTES)
            .await
    }
}

/// The API endpoint that `origin`'s own discovery document names (`GET
/// {origin}/api/.well-known/fluxer`), asked by a client of its own: no token, no installation
/// id, no `X-Fluxer-*` header, redirects followed only on `origin` (#1350). It confirms that a
/// reset link's origin, which an instance's discovery names as its web app, really serves that
/// instance (review of #1468, M2).
///
/// # Errors
///
/// A failed request, or an answer that is not a discovery document.
pub async fn web_app_api(origin: &url::Url) -> Result<String> {
    use crate::client::{CONNECT_TIMEOUT, REQUEST_TIMEOUT, USER_AGENT, same_origin_redirects};
    use crate::error::ApiError;

    let client = reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(REQUEST_TIMEOUT)
        .redirect(same_origin_redirects())
        .build()?;
    let url = format!(
        "{}/api/.well-known/fluxer",
        origin.as_str().trim_end_matches('/')
    );
    let response = client
        .get(url)
        .send()
        .await
        .map_err(|error| ApiError::Transport(error.without_url()))?;
    let status = response.status();
    let body = crate::client::read_capped(response, WEB_APP_DISCOVERY_MAX_BYTES).await?;
    if !status.is_success() {
        return Err(ApiError::Http {
            status: status.as_u16(),
            code: None,
            message: status.canonical_reason().unwrap_or("error").to_owned(),
        });
    }
    let doc: WellKnown = serde_json::from_slice(&body)?;
    Ok(doc.endpoints.api)
}
