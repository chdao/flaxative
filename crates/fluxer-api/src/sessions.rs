//! The account's sessions, the Devices page (Settings spec §8.4;
//! `api/auth/AuthController.ts:426-470`).

use fluxer_proto::models::{AuthSession, LogoutSessionsRequest};
use reqwest::Method;

use crate::client::{ApiClient, Sudo};
use crate::error::Result;

impl ApiClient {
    /// `GET /auth/sessions`: every session of the account, the current one marked. Never
    /// written to disk by any caller, never shown to the observer.
    pub async fn sessions(&self) -> Result<Vec<AuthSession>> {
        let request = self.request(Method::GET, self.api_url("/auth/sessions"));
        self.quiet_json(request).await
    }

    /// `POST /auth/sessions/logout` (204), sudo-capable: ends the sessions named by
    /// `session_id_hashes` (at most 100). There is no "all others" route: the caller sends
    /// every hash that is not the current one.
    pub async fn logout_sessions(&self, req: &LogoutSessionsRequest) -> Result<Sudo<()>> {
        let request = self
            .sudo_request(Method::POST, self.api_url("/auth/sessions/logout"))
            .json(req);
        self.quiet_sudo_empty(request).await
    }
}
