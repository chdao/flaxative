//! Data export ("harvest") and "Delete my messages" (Settings spec §9.3, §9.4;
//! `api/user/controllers/UserContentController.ts:191-333`,
//! `UserAccountController.ts:1295-1328`).

use fluxer_proto::Snowflake;
use fluxer_proto::models::{
    BulkDeleteMyMessagesRequest, Harvest, HarvestCreated, HarvestDownload, MessageFilter,
};
use reqwest::Method;

use crate::client::{ApiClient, Sudo};
use crate::error::Result;

impl ApiClient {
    /// `POST /users/@me/harvest` (no body): asks for an export of all the account's data.
    pub async fn request_harvest(&self) -> Result<HarvestCreated> {
        let request = self.request(Method::POST, self.api_url("/users/@me/harvest"));
        self.quiet_json(request).await
    }

    /// `POST /users/@me/harvest/filtered` with the filter (all ten members): an export of the
    /// messages it selects.
    pub async fn request_filtered_harvest(&self, filter: &MessageFilter) -> Result<HarvestCreated> {
        let request = self
            .request(Method::POST, self.api_url("/users/@me/harvest/filtered"))
            .json(filter);
        self.quiet_json(request).await
    }

    /// `GET /users/@me/harvest/latest`: the newest export, `None` when there is none.
    pub async fn latest_harvest(&self) -> Result<Option<Harvest>> {
        let request = self.request(Method::GET, self.api_url("/users/@me/harvest/latest"));
        self.quiet_json(request).await
    }

    /// `GET /users/@me/harvest/{id}/download`: a link to the finished export, good for seven
    /// days. The link is a credential: the caller opens it and keeps it nowhere.
    pub async fn harvest_download(&self, harvest: Snowflake) -> Result<HarvestDownload> {
        let request = self.request(
            Method::GET,
            self.api_url(&format!("/users/@me/harvest/{harvest}/download")),
        );
        self.quiet_json(request).await
    }

    /// `POST /users/@me/messages/bulk-delete-mine` (202), sudo-capable: schedules the deletion
    /// of the user's messages that the filter selects; the result arrives later as a system DM.
    pub async fn bulk_delete_my_messages(
        &self,
        req: &BulkDeleteMyMessagesRequest,
    ) -> Result<Sudo<()>> {
        let request = self
            .sudo_request(
                Method::POST,
                self.api_url("/users/@me/messages/bulk-delete-mine"),
            )
            .json(req);
        self.quiet_sudo_empty(request).await
    }
}
