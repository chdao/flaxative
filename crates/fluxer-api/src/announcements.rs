//! Announcement channels (Text chat spec §18.2.4): publishing a message to the channels that
//! follow it and the source of a published copy
//! (`fork:fluxer_api/src/api/channel/controllers/MessageController.ts:498-560`), and following
//! a channel (`ChannelFollowController.ts:22-53`).

use fluxer_proto::models::{CrosspostSource, FollowChannelRequest, FollowedChannel};
use fluxer_proto::{Message, Snowflake};
use reqwest::Method;

use crate::client::{ApiClient, Retry};
use crate::error::Result;

impl ApiClient {
    /// `POST /channels/{c}/messages/{m}/crosspost`: publishes the message; the message with
    /// `CROSSPOSTED` set. Never repeated: the server limits publishing per channel and per
    /// community, and a 429 is the cooldown.
    pub async fn crosspost(&self, channel: Snowflake, message: Snowflake) -> Result<Message> {
        let request = self.request(
            Method::POST,
            self.api_url(&format!("/channels/{channel}/messages/{message}/crosspost")),
        );
        self.execute_json(request, Retry::Never).await
    }

    /// `GET /channels/{c}/messages/{m}/crosspost-source`: the community a published copy came
    /// from.
    pub async fn crosspost_source(
        &self,
        channel: Snowflake,
        message: Snowflake,
    ) -> Result<CrosspostSource> {
        let request = self.request(
            Method::GET,
            self.api_url(&format!(
                "/channels/{channel}/messages/{message}/crosspost-source"
            )),
        );
        self.execute_json(request, Retry::Once).await
    }

    /// `POST /channels/{announcement}/followers`: copies of what `channel` publishes go to
    /// `req.webhook_channel_id` through a new webhook.
    pub async fn follow_channel(
        &self,
        channel: Snowflake,
        req: &FollowChannelRequest,
    ) -> Result<FollowedChannel> {
        let request = self
            .request(
                Method::POST,
                self.api_url(&format!("/channels/{channel}/followers")),
            )
            .json(req);
        self.execute_json(request, Retry::Never).await
    }
}
