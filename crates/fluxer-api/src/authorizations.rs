//! The applications the user authorized (Settings spec §8.7;
//! `api/oauth/controllers/OAuth2Controller.ts:350-416`). Neither route takes the identity
//! check.

use fluxer_proto::models::{OAuth2Authorization, RevokeAuthorizationsRequest};
use reqwest::Method;

use crate::client::ApiClient;
use crate::error::Result;

impl ApiClient {
    /// `GET /oauth2/@me/authorizations`: every application the user authorized, with its
    /// scopes.
    pub async fn authorizations(&self) -> Result<Vec<OAuth2Authorization>> {
        let request = self.request(Method::GET, self.api_url("/oauth2/@me/authorizations"));
        self.quiet_json(request).await
    }

    /// `POST /oauth2/@me/authorizations/revoke` (204) with `application_ids` (1 to 100).
    pub async fn revoke_authorizations(&self, req: &RevokeAuthorizationsRequest) -> Result<()> {
        let request = self
            .request(
                Method::POST,
                self.api_url("/oauth2/@me/authorizations/revoke"),
            )
            .json(req);
        self.quiet_empty(request).await
    }
}
