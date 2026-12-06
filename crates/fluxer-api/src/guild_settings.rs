//! The user's notification settings per guild and for DMs
//! (`api/user/controllers/UserAccountController.ts:867-915`).

use std::fmt;

use fluxer_proto::Snowflake;
use fluxer_proto::models::{UserGuildSettings, UserGuildSettingsPatch};
use reqwest::Method;

use crate::client::{ApiClient, Retry};
use crate::error::Result;

/// Whose notification settings a write is for: one guild's, or direct messages' (`@me`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum GuildKey {
    /// A guild the user is in.
    Guild(Snowflake),
    /// Direct messages and group DMs (`UserGuildSettings::guild_id` is `None`).
    Me,
}

/// The path segment: the guild id, or `@me`.
impl fmt::Display for GuildKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Guild(id) => write!(f, "{id}"),
            Self::Me => f.write_str("@me"),
        }
    }
}

/// `UserGuildSettings::guild_id`: `None` is direct messages.
impl From<Option<Snowflake>> for GuildKey {
    fn from(guild_id: Option<Snowflake>) -> Self {
        guild_id.map_or(Self::Me, Self::Guild)
    }
}

impl ApiClient {
    /// `PATCH /users/@me/guilds/{guild_id|@me}/settings`: changes the fields set in `patch`
    /// and returns the settings as they are now (a `USER_GUILD_SETTINGS_UPDATE` follows).
    /// `patch.channel_overrides`, when set, must be the whole map: the server replaces the
    /// stored one with it. Never repeated after a 429.
    pub async fn patch_user_guild_settings(
        &self,
        guild: GuildKey,
        patch: &UserGuildSettingsPatch,
    ) -> Result<UserGuildSettings> {
        let request = self
            .request(
                Method::PATCH,
                self.api_url(&format!("/users/@me/guilds/{guild}/settings")),
            )
            .json(patch);
        self.execute_json(request, Retry::Never).await
    }
}
