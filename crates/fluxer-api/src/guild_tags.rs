//! Community tags (#1530): the tag card, a community's tag, and the tag a user wears.
//!
//! Routes of the client/server contract of 2026-11-30. The client sends none of them unless
//! the account's live READY listed `guild_tags` (`flaxative_core::effect::gate_tags`).

use fluxer_proto::Snowflake;
use fluxer_proto::models::{
    GuildTagCard, GuildTagRequest, UserTag, WearGuildTagRequest, WearGuildTagResponse,
};
use reqwest::Method;

use crate::client::{ApiClient, Retry};
use crate::error::Result;

/// The nested validation codes of `PUT /guilds/{g}/tag` a caller tells apart: a badge emoji
/// that is not one of the community's, a badge that is not a single Unicode emoji. They are
/// lifted out of the `INVALID_FORM_BODY` that carries them (`ApiError::Http::code`).
pub(crate) const GUILD_TAG_VALIDATION_CODES: [&str; 2] =
    ["CUSTOM_EMOJI_NOT_FOUND", "NOT_A_VALID_UNICODE_EMOJI"];

impl ApiClient {
    /// `GET /guild-tags/{guild_id}`: the tag card of a community that has a tag (any logged-in
    /// user; 404 when it has none).
    pub async fn guild_tag_card(&self, guild: Snowflake) -> Result<GuildTagCard> {
        let request = self.request(Method::GET, self.api_url(&format!("/guild-tags/{guild}")));
        self.execute_json(request, Retry::Once).await
    }

    /// `PUT /guilds/{guild_id}/tag` (`MANAGE_GUILD`): sets the community's tag. The answer's
    /// body is not read: `GUILD_UPDATE` and `GUILD_TAG_UPDATE` carry the change.
    pub async fn set_guild_tag(&self, guild: Snowflake, req: &GuildTagRequest) -> Result<()> {
        let request = self
            .request(Method::PUT, self.api_url(&format!("/guilds/{guild}/tag")))
            .json(req);
        self.execute(request, Retry::Never).await.map(|_| ())
    }

    /// `DELETE /guilds/{guild_id}/tag` (`MANAGE_GUILD`): removes the community's tag (and takes
    /// it off its wearers).
    pub async fn remove_guild_tag(&self, guild: Snowflake) -> Result<()> {
        let request = self.request(
            Method::DELETE,
            self.api_url(&format!("/guilds/{guild}/tag")),
        );
        self.execute(request, Retry::Never).await.map(|_| ())
    }

    /// `PUT /users/@me/guild-tag` `{guild_id | null}`: wears that community's tag, or none.
    /// The answer is `{tag: UserTag | null}`; `None` when it cannot be read (`USER_UPDATE`
    /// follows either way).
    pub async fn wear_guild_tag(
        &self,
        req: &WearGuildTagRequest,
    ) -> Result<Option<Option<UserTag>>> {
        let request = self
            .request(Method::PUT, self.api_url("/users/@me/guild-tag"))
            .json(req);
        let body = self.execute(request, Retry::Never).await?;
        Ok(serde_json::from_slice::<WearGuildTagResponse>(&body)
            .ok()
            .map(|answer| answer.tag))
    }

    /// `GET /users/@me/guild-tag`: the tag the user chose, `{tag: UserTag | null}`. It answers
    /// the choice even while the profile is hidden or restricted (when READY and `USER_UPDATE`
    /// say `null`), so the Profile selector reads it. `None` when the answer cannot be read.
    pub async fn my_guild_tag(&self) -> Result<Option<Option<UserTag>>> {
        let request = self.request(Method::GET, self.api_url("/users/@me/guild-tag"));
        let body = self.execute(request, Retry::Once).await?;
        Ok(serde_json::from_slice::<WearGuildTagResponse>(&body)
            .ok()
            .map(|answer| answer.tag))
    }
}
