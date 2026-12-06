//! Threads (`api/channel/controllers/ThreadController.ts`): start one, list a guild's active
//! ones and a channel's archived ones, join and leave, edit one, add and remove members, and
//! the user's notification settings (`ThreadMemberSettingsController.ts`).

use fluxer_proto::models::forum::{THREAD_ARCHIVED_LIMIT_MAX, THREAD_ARCHIVED_LIMIT_MIN};
use fluxer_proto::models::{
    ActiveThreads, ArchivedThreads, ArchivedThreadsQuery, EditThreadRequest,
    ThreadMemberSettingsPatch,
};
use fluxer_proto::{Channel, Snowflake, ThreadCreate, ThreadCreateFromMessage};
use reqwest::Method;

use crate::client::{ApiClient, Retry};
use crate::error::Result;

impl ApiClient {
    /// `POST /channels/{c}/messages/{m}/threads` (201): a thread started from a message; it
    /// gets the message's id.
    pub async fn create_thread_from_message(
        &self,
        channel: Snowflake,
        message: Snowflake,
        req: &ThreadCreateFromMessage,
    ) -> Result<Channel> {
        let request = self
            .request(
                Method::POST,
                self.api_url(&format!("/channels/{channel}/messages/{message}/threads")),
            )
            .json(req);
        self.execute_json(request, Retry::Never).await
    }

    /// `POST /channels/{c}/threads` (201): a thread without a starter message.
    pub async fn create_thread(&self, channel: Snowflake, req: &ThreadCreate) -> Result<Channel> {
        let request = self
            .request(
                Method::POST,
                self.api_url(&format!("/channels/{channel}/threads")),
            )
            .json(req);
        self.execute_json(request, Retry::Never).await
    }

    /// `GET /guilds/{id}/threads/active`: the guild's active threads the user can see, and the
    /// user's membership of each joined one.
    pub async fn active_threads(&self, guild: Snowflake) -> Result<ActiveThreads> {
        let request = self.request(
            Method::GET,
            self.api_url(&format!("/guilds/{guild}/threads/active")),
        );
        self.execute_json(request, Retry::Once).await
    }

    /// `PUT /channels/{thread}/thread-members/@me` (204).
    pub async fn join_thread(&self, thread: Snowflake) -> Result<()> {
        let request = self.request(
            Method::PUT,
            self.api_url(&format!("/channels/{thread}/thread-members/@me")),
        );
        self.execute_empty(request, Retry::Never).await
    }

    /// `DELETE /channels/{thread}/thread-members/@me` (204).
    pub async fn leave_thread(&self, thread: Snowflake) -> Result<()> {
        let request = self.request(
            Method::DELETE,
            self.api_url(&format!("/channels/{thread}/thread-members/@me")),
        );
        self.execute_empty(request, Retry::Never).await
    }

    /// `GET /channels/{parent}/threads/archived/public`: archived public threads of a text or
    /// announcement channel, newest archived first, before `query.before` (a timestamp).
    pub async fn archived_public_threads(
        &self,
        channel: Snowflake,
        query: &ArchivedThreadsQuery,
    ) -> Result<ArchivedThreads> {
        self.archived_threads(
            &format!("/channels/{channel}/threads/archived/public"),
            &query.to_query(),
        )
        .await
    }

    /// `GET /channels/{parent}/threads/archived/private`: archived private threads (needs
    /// MANAGE_THREADS), paged like [`ApiClient::archived_public_threads`].
    pub async fn archived_private_threads(
        &self,
        channel: Snowflake,
        query: &ArchivedThreadsQuery,
    ) -> Result<ArchivedThreads> {
        self.archived_threads(
            &format!("/channels/{channel}/threads/archived/private"),
            &query.to_query(),
        )
        .await
    }

    /// `GET /channels/{parent}/users/@me/threads/archived/private`: the archived private
    /// threads the user joined. Pages by thread id (`before`, `JoinedArchivedThreadsQuery`);
    /// `limit` is clamped to 2–100.
    pub async fn my_archived_private_threads(
        &self,
        channel: Snowflake,
        before: Option<Snowflake>,
        limit: u8,
    ) -> Result<ArchivedThreads> {
        let mut query = Vec::with_capacity(2);
        if let Some(before) = before {
            query.push(("before", before.to_string()));
        }
        query.push((
            "limit",
            limit
                .clamp(THREAD_ARCHIVED_LIMIT_MIN, THREAD_ARCHIVED_LIMIT_MAX)
                .to_string(),
        ));
        self.archived_threads(
            &format!("/channels/{channel}/users/@me/threads/archived/private"),
            &query,
        )
        .await
    }

    async fn archived_threads(
        &self,
        path: &str,
        query: &[(&'static str, String)],
    ) -> Result<ArchivedThreads> {
        let request = self.request(Method::GET, self.api_url(path)).query(query);
        self.execute_json(request, Retry::Once).await
    }

    /// `PATCH /channels/{thread}`: renames, closes or reopens, locks or unlocks a thread,
    /// changes its settings, or a post's tags and `PINNED` flag; the thread as it is now.
    pub async fn edit_thread(&self, thread: Snowflake, req: &EditThreadRequest) -> Result<Channel> {
        let request = self
            .request(Method::PATCH, self.api_url(&format!("/channels/{thread}")))
            .json(req);
        self.execute_json(request, Retry::Never).await
    }

    /// `PUT /channels/{thread}/thread-members/{user}` (204): adds someone to a thread.
    pub async fn add_thread_member(&self, thread: Snowflake, user: Snowflake) -> Result<()> {
        let request = self.request(
            Method::PUT,
            self.api_url(&format!("/channels/{thread}/thread-members/{user}")),
        );
        self.execute_empty(request, Retry::Never).await
    }

    /// `DELETE /channels/{thread}/thread-members/{user}` (204): removes someone from a thread.
    pub async fn remove_thread_member(&self, thread: Snowflake, user: Snowflake) -> Result<()> {
        let request = self.request(
            Method::DELETE,
            self.api_url(&format!("/channels/{thread}/thread-members/{user}")),
        );
        self.execute_empty(request, Retry::Never).await
    }

    /// `PATCH /channels/{thread}/thread-members/@me/settings`: the user's notification level
    /// and mute for a thread they joined. The server answers the membership (200) or 204 when
    /// nothing changed; the change itself arrives as `THREAD_MEMBER_UPDATE`, so the body is
    /// not read.
    pub async fn patch_thread_member_settings(
        &self,
        thread: Snowflake,
        req: &ThreadMemberSettingsPatch,
    ) -> Result<()> {
        let request = self
            .request(
                Method::PATCH,
                self.api_url(&format!("/channels/{thread}/thread-members/@me/settings")),
            )
            .json(req);
        self.execute_empty(request, Retry::Never).await
    }
}
