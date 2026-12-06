//! DMs and group DMs (`api/channel/controllers/ChannelController.ts`,
//! `api/user/controllers/UserChannelController.ts`); fetching and deleting any channel.
//! Relationships are in `relationships.rs`.

use fluxer_proto::models::{CreateGroupDmRequest, EditChannelRequest, LeaveGroupQuery};
use fluxer_proto::{Channel, Snowflake};
use reqwest::Method;

use crate::client::{ApiClient, Retry};
use crate::error::Result;

impl ApiClient {
    /// `POST /users/@me/channels` with `{recipients}`: a new group DM with the user and up to
    /// 49 others. The server may ask for a captcha, which the client solves.
    pub async fn create_group_dm(&self, req: &CreateGroupDmRequest) -> Result<Channel> {
        let request = self
            .request(Method::POST, self.api_url("/users/@me/channels"))
            .json(req);
        self.execute_json(request, Retry::Never).await
    }

    /// `PUT /channels/{id}/recipients/{user}` (204): adds someone to a group DM.
    pub async fn add_recipient(&self, channel: Snowflake, user: Snowflake) -> Result<()> {
        let request = self.request(
            Method::PUT,
            self.api_url(&format!("/channels/{channel}/recipients/{user}")),
        );
        self.execute_empty(request, Retry::Never).await
    }

    /// `DELETE /channels/{id}/recipients/{user}` (204): removes someone from a group DM.
    pub async fn remove_recipient(&self, channel: Snowflake, user: Snowflake) -> Result<()> {
        let request = self.request(
            Method::DELETE,
            self.api_url(&format!("/channels/{channel}/recipients/{user}")),
        );
        self.execute_empty(request, Retry::Never).await
    }

    /// `PATCH /channels/{id}`: renames a group DM or changes its icon; the channel as it is
    /// now. The icon is the user's image as a `data:` URI, so the exchange bypasses the
    /// observer: no file content in `--record` output.
    pub async fn edit_channel(
        &self,
        channel: Snowflake,
        req: &EditChannelRequest,
    ) -> Result<Channel> {
        let api = self.unobserved();
        let request = api
            .request(Method::PATCH, api.api_url(&format!("/channels/{channel}")))
            .json(req);
        api.execute_json(request, Retry::Never).await
    }

    /// `GET /channels/{id}`: one channel, thread or forum post, for one the store does not
    /// know (a link to it, a jump to one of its messages).
    pub async fn get_channel(&self, channel: Snowflake) -> Result<Channel> {
        let request = self.request(Method::GET, self.api_url(&format!("/channels/{channel}")));
        self.execute_json(request, Retry::Once).await
    }

    /// `DELETE /channels/{id}` (204): deletes a channel, a thread or a forum post (the
    /// owner, or MANAGE_THREADS for a thread). The same request as
    /// [`ApiClient::close_channel`], named for what it does to a guild channel.
    pub async fn delete_channel(&self, channel: Snowflake) -> Result<()> {
        self.close_channel(channel).await
    }

    /// `DELETE /channels/{id}` (204): closes a DM, or leaves a group DM (with its system
    /// message, as the original does unless asked to be silent).
    pub async fn close_channel(&self, channel: Snowflake) -> Result<()> {
        let request = self.request(
            Method::DELETE,
            self.api_url(&format!("/channels/{channel}")),
        );
        self.execute_empty(request, Retry::Never).await
    }

    /// `DELETE /channels/{id}` (204) for a group DM, with the leave modal's switches: `silent`
    /// skips the system leave message, `delete_messages` deletes the user's messages in the
    /// group first (the server requires sudo verification for it). Each travels as
    /// `?silent=true` / `?delete_messages=true` only when true (`useLeaveGroup.tsx`).
    pub async fn leave_group_dm(
        &self,
        channel: Snowflake,
        silent: bool,
        delete_messages: bool,
    ) -> Result<()> {
        let request = self
            .request(
                Method::DELETE,
                self.api_url(&format!("/channels/{channel}")),
            )
            .query(&LeaveGroupQuery {
                silent,
                delete_messages,
            });
        self.execute_empty(request, Retry::Never).await
    }
}
