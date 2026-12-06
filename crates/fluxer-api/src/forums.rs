//! Forum and media channels (Text chat spec §18.3): creating a post
//! (`fork:fluxer_api/src/api/channel/controllers/ThreadController.ts:113-131,172-228`),
//! searching a channel's threads and fetching post previews (`ForumController.ts:39-97`).
//! Every route here is behind `ChannelThreadsRouteGuard`, which needs the `channel_threads`
//! feature the client announces in `X-Fluxer-Features` on every request.

use fluxer_proto::Snowflake;
use fluxer_proto::models::forum::POST_DATA_MAX_IDS;
use fluxer_proto::models::{
    ForumPostCreated, PostData, PostDataRequest, StartForumPost, ThreadSearchQuery,
    ThreadSearchResponse,
};
use reqwest::Method;

use crate::client::{ApiClient, Retry};
use crate::error::Result;
use crate::uploads::{Progress, UploadFile, attachments_for};

impl ApiClient {
    /// `POST /channels/{forum}/threads` (201) as JSON: a new post in a forum or media channel,
    /// with its starter message. Also the last step of the presigned path, with
    /// `upload_filename` in each of `req.message.attachments`. Never repeated.
    pub async fn create_forum_post(
        &self,
        forum: Snowflake,
        req: &StartForumPost,
    ) -> Result<ForumPostCreated> {
        let request = self
            .request(
                Method::POST,
                self.api_url(&format!("/channels/{forum}/threads")),
            )
            .json(req);
        self.execute_json(request, Retry::Never).await
    }

    /// `POST /channels/{forum}/threads` (201) as `multipart/form-data`, as the original sends
    /// a post with files (`feat/forum/commands/ForumCommands.ts:58-91`): `payload_json` is
    /// `req` with `message.attachments[i].id = i`, file `i` is the part `files[i]`. `progress`
    /// follows the files' bytes. Never repeated; not shown to the observer.
    pub async fn create_forum_post_with_files(
        &self,
        forum: Snowflake,
        req: &StartForumPost,
        files: Vec<UploadFile>,
        progress: Progress,
    ) -> Result<ForumPostCreated> {
        let mut payload = req.clone();
        payload.message.attachments = attachments_for(&req.message.attachments, &files);
        let payload = serde_json::to_string(&payload)?;
        self.post_multipart(
            &format!("/channels/{forum}/threads"),
            payload,
            files,
            progress,
        )
        .await
    }

    /// `GET /channels/{channel}/threads/search`: one page of threads (posts, in a forum),
    /// or [`ThreadSearchResponse::NotReady`] (HTTP 202) while the guild's index is built;
    /// search again after its `retry_after_s`.
    pub async fn search_threads(
        &self,
        channel: Snowflake,
        query: &ThreadSearchQuery,
    ) -> Result<ThreadSearchResponse> {
        let request = self
            .request(
                Method::GET,
                self.api_url(&format!("/channels/{channel}/threads/search")),
            )
            .query(&query.to_query());
        self.execute_json(request, Retry::Once).await
    }

    /// `POST /channels/{forum}/post-data`: the owner and starter message of each post, in
    /// requests of at most [`POST_DATA_MAX_IDS`] ids, merged. No request for an empty list.
    pub async fn post_data(&self, forum: Snowflake, posts: &[Snowflake]) -> Result<PostData> {
        let mut data = PostData::default();
        for chunk in posts.chunks(POST_DATA_MAX_IDS) {
            let body = PostDataRequest {
                thread_ids: chunk.to_vec(),
            };
            let request = self
                .request(
                    Method::POST,
                    self.api_url(&format!("/channels/{forum}/post-data")),
                )
                .json(&body);
            let page: PostData = self.execute_json(request, Retry::Once).await?;
            data.threads.extend(page.threads);
        }
        Ok(data)
    }
}
