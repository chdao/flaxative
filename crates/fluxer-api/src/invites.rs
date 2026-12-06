//! Invites (`api/invite/InviteController.ts`): reading, accepting, creating, listing and
//! revoking them,
//! as the original does (`feat/invite/commands/InviteCommands.tsx`, `InviteModal.tsx`).

use fluxer_proto::Snowflake;
use fluxer_proto::models::{ChannelInviteCreate, InviteMetadata, InviteResponse};
use reqwest::Method;
use serde_json::json;

use crate::client::{ApiClient, Retry};
use crate::error::Result;

impl ApiClient {
    /// `GET /invites/{code}`: what the invite leads to, without using it. The route needs no
    /// authentication (`security: []`), so the token is not sent with it.
    pub async fn invite(&self, code: &str) -> Result<InviteResponse> {
        let api = self.anonymous();
        let request = api.request(Method::GET, invite_url(&api, code));
        api.execute_json(request, Retry::Once).await
    }

    /// `POST /invites/{code}` with `{}`: joins the guild or group DM; the invite as answered.
    /// Refusals keep their code (`UNKNOWN_INVITE`, `INVITES_DISABLED`, `MAX_GUILDS`, ...).
    pub async fn accept_invite(&self, code: &str) -> Result<InviteResponse> {
        let request = self
            .request(Method::POST, invite_url(self, code))
            .json(&json!({}));
        self.execute_json(request, Retry::Never).await
    }

    /// `POST /channels/{id}/invites`: a new invite to the channel, with its metadata.
    pub async fn create_channel_invite(
        &self,
        channel: Snowflake,
        req: &ChannelInviteCreate,
    ) -> Result<InviteMetadata> {
        let request = self
            .request(
                Method::POST,
                self.api_url(&format!("/channels/{channel}/invites")),
            )
            .json(req);
        self.execute_json(request, Retry::Never).await
    }

    /// `GET /channels/{id}/invites`: the channel's active invites (needs permission to manage
    /// them).
    pub async fn channel_invites(&self, channel: Snowflake) -> Result<Vec<InviteMetadata>> {
        let request = self.request(
            Method::GET,
            self.api_url(&format!("/channels/{channel}/invites")),
        );
        self.execute_json(request, Retry::Once).await
    }

    /// `GET /guilds/{id}/invites`: every active invite of the community, for its Invites tab
    /// (needs MANAGE_GUILD).
    pub async fn list_guild_invites(&self, guild: Snowflake) -> Result<Vec<InviteMetadata>> {
        let request = self.request(
            Method::GET,
            self.api_url(&format!("/guilds/{guild}/invites")),
        );
        self.execute_json(request, Retry::Once).await
    }

    /// `DELETE /invites/{code}` (204): "Revoke invite". The server announces it with
    /// `INVITE_DELETE`.
    pub async fn delete_invite(&self, code: &str) -> Result<()> {
        let request = self.request(Method::DELETE, invite_url(self, code));
        self.execute_empty(request, Retry::Never).await
    }
}

/// `/invites/{code}`, the code percent-encoded as one path segment.
fn invite_url(api: &ApiClient, code: &str) -> String {
    let mut url = api.api_url("/invites/");
    url.extend(url::form_urlencoded::byte_serialize(code.as_bytes()));
    url
}
