//! Guild channel administration (Server administration spec §3.6–3.8): the settings screen's
//! `PATCH /channels/{id}` (`api/channel/controllers/ChannelController.ts`), the reorder of
//! `PATCH /guilds/{id}/channels` (`api/guild/controllers/GuildChannelController.ts`) and the
//! announcement follower count (`ChannelFollowController.ts`), as the original sends them
//! (`feat/channel/commands/ChannelCommands.ts`, `GuildCommands.ts` `moveChannel`).
//!
//! Deleting a guild channel is [`ApiClient::delete_channel`] (`DELETE /channels/{id}`).

use fluxer_proto::models::{ChannelPosition, ChannelUpdateRequest, FollowerStats};
use fluxer_proto::{Channel, Snowflake};
use reqwest::Method;

use crate::client::{ApiClient, Retry};
use crate::error::Result;

impl ApiClient {
    /// `PATCH /channels/{id}` with only the set fields of `req` (Overview, the announcement
    /// switch, the voice fields, or the whole override list); the channel as it is now. The
    /// server announces it with `CHANNEL_UPDATE`. A refusal keeps its code
    /// (`MISSING_PERMISSIONS`, `INVALID_FORM_BODY` with the fields' messages).
    pub async fn update_channel(
        &self,
        channel: Snowflake,
        req: &ChannelUpdateRequest,
    ) -> Result<Channel> {
        let request = self
            .request(Method::PATCH, self.api_url(&format!("/channels/{channel}")))
            .json(req);
        self.execute_json(request, Retry::Never).await
    }

    /// `PATCH /guilds/{id}/channels` (204): moves channels; a drag sends one element
    /// ([`ChannelPosition::moved`]). The server announces the result with
    /// `CHANNEL_UPDATE_BULK`.
    pub async fn update_channel_positions(
        &self,
        guild: Snowflake,
        positions: &[ChannelPosition],
    ) -> Result<()> {
        let request = self
            .request(
                Method::PATCH,
                self.api_url(&format!("/guilds/{guild}/channels")),
            )
            .json(positions);
        self.execute_empty(request, Retry::Never).await
    }

    /// `GET /channels/{id}/follower-stats`: who follows an announcement channel (turning the
    /// announcement switch off asks first when someone does).
    pub async fn follower_stats(&self, channel: Snowflake) -> Result<FollowerStats> {
        let request = self.request(
            Method::GET,
            self.api_url(&format!("/channels/{channel}/follower-stats")),
        );
        self.execute_json(request, Retry::Once).await
    }
}
