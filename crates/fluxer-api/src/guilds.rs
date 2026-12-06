//! Guild membership (`api/guild/controllers/GuildBaseController.ts`), creating its channels
//! (`GuildChannelController.ts`) and member voice moderation (`GuildMemberController.ts`), as
//! the original sends them (`AddGuildModal.tsx`, `ChannelCreateModalUtils.ts`,
//! `useLeaveGuild.tsx`, `feat/member/commands/GuildMemberCommands.ts:35,66`); the community's
//! settings, its deletion and its ownership transfer (server administration), the three
//! requests that may need the identity check.

use fluxer_proto::models::{
    GuildChannelCreate, GuildCreateRequest, GuildDeleteRequest, GuildUpdateRequest,
    LeaveGuildQuery, MemberVoicePatch, TransferOwnershipRequest,
};
use fluxer_proto::{Channel, Guild, Snowflake};
use reqwest::Method;

use crate::client::{ApiClient, Retry, Sudo};
use crate::error::Result;

impl ApiClient {
    /// `POST /guilds` with `{name, icon?}`: a new community, the current user its owner; the
    /// guild as created (open its `system_channel_id`). The icon is the user's image as a
    /// `data:` URI, so the exchange bypasses the observer: no file content in `--record`
    /// output.
    pub async fn create_guild(&self, req: &GuildCreateRequest) -> Result<Guild> {
        let api = self.unobserved();
        let request = api.request(Method::POST, api.api_url("/guilds")).json(req);
        api.execute_json(request, Retry::Never).await
    }

    /// `POST /guilds/{id}/channels`: a new channel or category (#663); the channel as created.
    /// The server announces it with `CHANNEL_CREATE`, which is what puts it in the store. A
    /// refusal keeps its code (`MISSING_PERMISSIONS`, `MAX_GUILD_CHANNELS`,
    /// `MAX_CATEGORY_CHANNELS`, `INVALID_FORM_BODY` with the name's messages).
    pub async fn create_guild_channel(
        &self,
        guild: Snowflake,
        req: &GuildChannelCreate,
    ) -> Result<Channel> {
        let request = self
            .request(
                Method::POST,
                self.api_url(&format!("/guilds/{guild}/channels")),
            )
            .json(req);
        self.execute_json(request, Retry::Never).await
    }

    /// `DELETE /users/@me/guilds/{id}` (204): leaves a community. `delete_messages` adds
    /// `?delete_messages=true` (only when true), for which the server requires sudo
    /// verification. The owner cannot leave (`CANNOT_LEAVE_GUILD_AS_OWNER`).
    pub async fn leave_guild(&self, guild: Snowflake, delete_messages: bool) -> Result<()> {
        let request = self
            .request(
                Method::DELETE,
                self.api_url(&format!("/users/@me/guilds/{guild}")),
            )
            .query(&LeaveGuildQuery { delete_messages });
        self.execute_empty(request, Retry::Never).await
    }

    /// `PATCH /guilds/{gid}/members/{uid}` with only the voice fields of `patch`: server mute
    /// `{mute}`, deafen `{deaf}`, move `{channel_id, connection_id?}` or disconnect
    /// `{channel_id: null, connection_id?}` (#134). The member the server answers with is not
    /// read (`VOICE_STATE_UPDATE` carries the change); a refusal keeps its code
    /// (`MISSING_PERMISSIONS`, `USER_NOT_IN_VOICE`, `UNKNOWN_MEMBER`).
    pub async fn update_member_voice(
        &self,
        guild: Snowflake,
        user: Snowflake,
        patch: &MemberVoicePatch,
    ) -> Result<()> {
        let request = self
            .request(
                Method::PATCH,
                self.api_url(&format!("/guilds/{guild}/members/{user}")),
            )
            .json(patch);
        self.execute_empty(request, Retry::Never).await
    }

    /// `PATCH /guilds/{id}` (`GuildBaseController.ts:211-248`) with only the fields of `req`
    /// that are set: the community's Overview and Moderation settings, and the whole feature
    /// list. Sudo-capable: a change of `mfa_level` is refused with 403 `SUDO_MODE_REQUIRED`
    /// until the identity check's answer is in `req.sudo` or the client holds a token
    /// ([`ApiClient::with_sudo_token`]). The guild as saved (`GUILD_UPDATE` follows), and the
    /// token the answer carried. A validation refusal naming fields is [`ApiError::Invalid`]
    /// (the Overview shows them under its fields, #749).
    ///
    /// [`ApiError::Invalid`]: crate::ApiError::Invalid
    pub async fn update_guild(
        &self,
        guild: Snowflake,
        req: &GuildUpdateRequest,
    ) -> Result<Sudo<Guild>> {
        let request = self
            .sudo_request(Method::PATCH, self.api_url(&format!("/guilds/{guild}")))
            .json(req);
        self.execute_sudo_form_json(request, Retry::Never).await
    }

    /// `POST /guilds/{id}/delete` (204, `GuildBaseController.ts:250-277`): deletes the
    /// community; only the owner may, and always through the identity check (`{}` on a first
    /// try, then the answer in `req.sudo`). `GUILD_DELETE` follows. The token the answer
    /// carried.
    pub async fn delete_guild(
        &self,
        guild: Snowflake,
        req: &GuildDeleteRequest,
    ) -> Result<Sudo<()>> {
        let request = self
            .sudo_request(
                Method::POST,
                self.api_url(&format!("/guilds/{guild}/delete")),
            )
            .json(req);
        self.execute_sudo_empty(request, Retry::Never).await
    }

    /// `POST /guilds/{id}/transfer-ownership` (`GuildMemberController.ts:194-224`)
    /// `{new_owner_id}`: only the owner may, through the identity check. The guild with its
    /// new `owner_id` (`GUILD_UPDATE` follows), and the token the answer carried.
    pub async fn transfer_ownership(
        &self,
        guild: Snowflake,
        req: &TransferOwnershipRequest,
    ) -> Result<Sudo<Guild>> {
        let request = self
            .sudo_request(
                Method::POST,
                self.api_url(&format!("/guilds/{guild}/transfer-ownership")),
            )
            .json(req);
        self.execute_sudo_json(request, Retry::Never).await
    }
}
