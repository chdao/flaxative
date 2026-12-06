//! Friends, friend requests and blocks (`api/user/controllers/UserRelationshipController.ts`),
//! sent as the original sends them (`feat/relationship/commands/RelationshipCommands.ts`).
//!
//! The server answers `POST`, `PUT` and `PATCH` with the relationship; the original does not
//! read it (`RELATIONSHIP_ADD|UPDATE` carries the change), and neither does this client, so a
//! change the server made is never reported as a failure because its answer did not decode.

use fluxer_proto::Snowflake;
use fluxer_proto::models::{
    FriendRequestByTag, Relationship, RelationshipNickname, RelationshipPut,
};
use reqwest::Method;
use serde_json::json;

use crate::client::{ApiClient, Retry};
use crate::error::Result;

impl ApiClient {
    /// `GET /users/@me/relationships`: friends, requests and blocks, each with the other user.
    pub async fn relationships(&self) -> Result<Vec<Relationship>> {
        let request = self.request(Method::GET, self.api_url("/users/@me/relationships"));
        self.execute_json(request, Retry::Once).await
    }

    /// `POST /users/@me/relationships` with `{username, discriminator}`: a friend request by
    /// tag (the add-friend form). A refusal keeps its code (`NO_USERS_WITH_FLUXERTAG_EXIST`,
    /// `DISCRIMINATOR_REQUIRED`, ...) in [`ApiError::Http`](crate::ApiError::Http).
    pub async fn send_friend_request_by_tag(&self, req: &FriendRequestByTag) -> Result<()> {
        let request = self
            .request(Method::POST, self.api_url("/users/@me/relationships"))
            .json(req);
        self.execute_empty(request, Retry::Never).await
    }

    /// `POST /users/@me/relationships/{id}` with `{}`: a friend request to a user the client
    /// knows.
    pub async fn send_friend_request(&self, user: Snowflake) -> Result<()> {
        let request = self
            .request(Method::POST, relationship_url(self, user))
            .json(&json!({}));
        self.execute_empty(request, Retry::Never).await
    }

    /// `PUT /users/@me/relationships/{id}` without a body: accepts their friend request.
    pub async fn accept_friend_request(&self, user: Snowflake) -> Result<()> {
        let request = self.request(Method::PUT, relationship_url(self, user));
        self.execute_empty(request, Retry::Never).await
    }

    /// `PUT /users/@me/relationships/{id}` with `{type: 2}`: blocks the user.
    pub async fn block_user(&self, user: Snowflake) -> Result<()> {
        let request = self
            .request(Method::PUT, relationship_url(self, user))
            .json(&RelationshipPut::block());
        self.execute_empty(request, Retry::Never).await
    }

    /// `DELETE /users/@me/relationships/{id}` (204): removes a friend, ignores an incoming
    /// request, cancels an outgoing one or unblocks; the same request for all four.
    pub async fn remove_relationship(&self, user: Snowflake) -> Result<()> {
        let request = self.request(Method::DELETE, relationship_url(self, user));
        self.execute_empty(request, Retry::Never).await
    }

    /// `PATCH /users/@me/relationships/{id}` with `{nickname}`: the friend's nickname,
    /// `None` sends `null` to clear it.
    pub async fn set_friend_nickname(
        &self,
        user: Snowflake,
        nickname: Option<String>,
    ) -> Result<()> {
        let request = self
            .request(Method::PATCH, relationship_url(self, user))
            .json(&RelationshipNickname { nickname });
        self.execute_empty(request, Retry::Never).await
    }
}

fn relationship_url(api: &ApiClient, user: Snowflake) -> String {
    api.api_url(&format!("/users/@me/relationships/{user}"))
}
