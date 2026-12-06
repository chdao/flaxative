//! Reports (`api/report/ReportController.ts`): the server-driven in-app flow and the legacy
//! fixed-category message report.

use fluxer_proto::models::{MessageReport, ReportFlow, ReportResponse, ReportSubmission};
use reqwest::Method;
use serde::Serialize;

use crate::client::{ApiClient, Retry};
use crate::error::Result;

/// The query of `GET /reports/flows/{target}` (`ReportFlowQuery`,
/// `ReportFlowSchemas.ts:57-64`); the client always asks for the in-app surface.
#[derive(Serialize)]
struct FlowQuery<'a> {
    surface: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    locale: Option<&'a str>,
}

impl ApiClient {
    /// `GET /reports/flows/{target}?surface=in_app[&locale=…]`: every screen of the report
    /// flow for `target` (`message` or `user`), in `locale` or, when `None`, the locale the
    /// server picks. An answer that does not parse is [`ApiError::Decode`]; the caller then
    /// falls back to [`ApiClient::report_message_legacy`].
    ///
    /// [`ApiError::Decode`]: crate::ApiError::Decode
    pub async fn report_flow(&self, target: &str, locale: Option<&str>) -> Result<ReportFlow> {
        let request = self
            .request(
                Method::GET,
                self.api_url(&format!("/reports/flows/{target}")),
            )
            .query(&FlowQuery {
                surface: "in_app",
                locale,
            });
        self.execute_json(request, Retry::Once).await
    }

    /// `POST /reports/flows/message/submissions`: files a message report from the path the
    /// reporter took through the flow. Never repeated after a 429.
    pub async fn submit_message_report(
        &self,
        submission: &ReportSubmission,
    ) -> Result<ReportResponse> {
        let request = self
            .request(
                Method::POST,
                self.api_url("/reports/flows/message/submissions"),
            )
            .json(submission);
        self.execute_json(request, Retry::Never).await
    }

    /// `POST /reports/message`: the legacy report with a fixed category (`other` when the
    /// flow cannot be used). Never repeated after a 429.
    pub async fn report_message_legacy(&self, report: &MessageReport) -> Result<ReportResponse> {
        let request = self
            .request(Method::POST, self.api_url("/reports/message"))
            .json(report);
        self.execute_json(request, Retry::Never).await
    }
}
