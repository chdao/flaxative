//! The template lookup of "Import Discord template" (#1533): carries out
//! `ApiRequest::FetchTemplate` through `flaxative_platform::template`, with the one
//! [`TemplateHttp`] of the client (its own `reqwest` client: never the API client, so no
//! token, cookie or Fluxer user agent can ride along) and the [`TemplateEndpoint`]: Discord's
//! API, or with `--devserver` the devserver's loopback copy, so the flow is tried end to end
//! without leaving the machine. Nothing here logs the code or the document.

use std::sync::Arc;

use flaxative_platform::template::{
    ReqwestTemplateHttp, TemplateEndpoint, TemplateHttp, fetch_template,
};
use fluxer_proto::models::{TemplateCode, TemplateDocument, TemplateFetchError};

/// Where and how template documents are fetched. Cheap to clone.
#[derive(Clone)]
pub struct TemplateLookup {
    http: Arc<dyn TemplateHttp>,
    endpoint: TemplateEndpoint,
}

impl TemplateLookup {
    /// `http` asking `endpoint`.
    #[must_use]
    pub fn new(http: Arc<dyn TemplateHttp>, endpoint: TemplateEndpoint) -> Self {
        Self { http, endpoint }
    }

    /// The real lookup: Discord's API, through [`ReqwestTemplateHttp`].
    #[must_use]
    pub fn discord() -> Self {
        Self::new(
            Arc::new(ReqwestTemplateHttp::new()),
            TemplateEndpoint::discord(),
        )
    }

    /// Fetches and reads the template `code`: one `GET`, nothing else.
    pub(crate) async fn fetch(
        &self,
        code: &TemplateCode,
    ) -> Result<TemplateDocument, TemplateFetchError> {
        fetch_template(self.http.as_ref(), &self.endpoint, code).await
    }
}

impl std::fmt::Debug for TemplateLookup {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TemplateLookup")
            .field("endpoint", &self.endpoint)
            .finish_non_exhaustive()
    }
}
