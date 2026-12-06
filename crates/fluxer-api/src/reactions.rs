//! Reactions (`api/channel/controllers/MessageInteractionController.ts`): add and remove, and
//! who reacted. The emoji is one path segment, [`ReactionEmoji::path_segment`].

use fluxer_proto::{ReactionEmoji, Snowflake, models::ReactionUsersPage};
use reqwest::Method;

use crate::client::{ApiClient, Retry};
use crate::error::Result;

impl ApiClient {
    /// `/channels/{c}/messages/{m}/reactions/{emoji}{rest}` under the API prefix.
    fn reaction_url(
        &self,
        channel: Snowflake,
        message: Snowflake,
        emoji: &ReactionEmoji,
        rest: &str,
    ) -> String {
        self.api_url(&format!(
            "/channels/{channel}/messages/{message}/reactions/{}{rest}",
            emoji.path_segment()
        ))
    }

    /// `PUT …/reactions/{emoji}/@me` (204): the user reacts with `emoji`.
    pub async fn add_reaction(
        &self,
        channel: Snowflake,
        message: Snowflake,
        emoji: &ReactionEmoji,
    ) -> Result<()> {
        let request = self.request(
            Method::PUT,
            self.reaction_url(channel, message, emoji, "/@me"),
        );
        self.execute_empty(request, Retry::Never).await
    }

    /// `DELETE …/reactions/{emoji}/@me` (204): the user takes their reaction back.
    pub async fn remove_own_reaction(
        &self,
        channel: Snowflake,
        message: Snowflake,
        emoji: &ReactionEmoji,
    ) -> Result<()> {
        let request = self.request(
            Method::DELETE,
            self.reaction_url(channel, message, emoji, "/@me"),
        );
        self.execute_empty(request, Retry::Never).await
    }

    /// `DELETE …/reactions/{emoji}/{user}` (204): removes someone else's reaction
    /// (MANAGE_MESSAGES, guilds only).
    pub async fn remove_user_reaction(
        &self,
        channel: Snowflake,
        message: Snowflake,
        emoji: &ReactionEmoji,
        user: Snowflake,
    ) -> Result<()> {
        let request = self.request(
            Method::DELETE,
            self.reaction_url(channel, message, emoji, &format!("/{user}")),
        );
        self.execute_empty(request, Retry::Never).await
    }

    /// `DELETE …/reactions/{emoji}` (204): removes every reaction with `emoji`.
    pub async fn remove_emoji_reactions(
        &self,
        channel: Snowflake,
        message: Snowflake,
        emoji: &ReactionEmoji,
    ) -> Result<()> {
        let request = self.request(
            Method::DELETE,
            self.reaction_url(channel, message, emoji, ""),
        );
        self.execute_empty(request, Retry::Never).await
    }

    /// `DELETE /channels/{c}/messages/{m}/reactions` (204): removes every reaction.
    pub async fn remove_all_reactions(&self, channel: Snowflake, message: Snowflake) -> Result<()> {
        let request = self.request(
            Method::DELETE,
            self.api_url(&format!("/channels/{channel}/messages/{message}/reactions")),
        );
        self.execute_empty(request, Retry::Never).await
    }

    /// `GET …/reactions/{emoji}/users?limit=&after=`: one page of who reacted with `emoji`.
    /// `limit` is 1–100; `after` is the previous page's
    /// [`next_after`](ReactionUsersPage::next_after), `None` for the first page.
    pub async fn reaction_users(
        &self,
        channel: Snowflake,
        message: Snowflake,
        emoji: &ReactionEmoji,
        after: Option<Snowflake>,
        limit: u8,
    ) -> Result<ReactionUsersPage> {
        let mut request = self
            .request(
                Method::GET,
                self.reaction_url(channel, message, emoji, "/users"),
            )
            .query(&[("limit", limit.to_string())]);
        if let Some(after) = after {
            request = request.query(&[("after", after.to_string())]);
        }
        self.execute_json(request, Retry::Once).await
    }
}
