//! Pins (`api/channel/controllers/MessageInteractionController.ts`): the pinned messages of a
//! channel, pin and unpin, and the pins acknowledgement.

use fluxer_proto::Snowflake;
use fluxer_proto::models::{PinsPage, PinsQuery};
use reqwest::Method;

use crate::client::{ApiClient, Retry};
use crate::error::Result;

impl ApiClient {
    /// `GET /channels/{id}/messages/pins?limit=&before=`: one page of pins, newest first. The
    /// cursor is the `pinned_at` of the oldest pin already shown.
    pub async fn pins(&self, channel: Snowflake, query: &PinsQuery) -> Result<PinsPage> {
        let request = self
            .request(
                Method::GET,
                self.api_url(&format!("/channels/{channel}/messages/pins")),
            )
            .query(query);
        self.execute_json(request, Retry::Once).await
    }

    /// `PUT /channels/{c}/pins/{m}` (204). The server answers with `CHANNEL_PINS_UPDATE`, a
    /// system message and a `MESSAGE_UPDATE`.
    pub async fn pin(&self, channel: Snowflake, message: Snowflake) -> Result<()> {
        let request = self.request(
            Method::PUT,
            self.api_url(&format!("/channels/{channel}/pins/{message}")),
        );
        self.execute_empty(request, Retry::Never).await
    }

    /// `DELETE /channels/{c}/pins/{m}` (204).
    pub async fn unpin(&self, channel: Snowflake, message: Snowflake) -> Result<()> {
        let request = self.request(
            Method::DELETE,
            self.api_url(&format!("/channels/{channel}/pins/{message}")),
        );
        self.execute_empty(request, Retry::Never).await
    }

    /// `POST /channels/{id}/pins/ack` (204): the user saw the channel's pins.
    pub async fn ack_pins(&self, channel: Snowflake) -> Result<()> {
        let request = self.request(
            Method::POST,
            self.api_url(&format!("/channels/{channel}/pins/ack")),
        );
        self.execute_empty(request, Retry::Never).await
    }
}
