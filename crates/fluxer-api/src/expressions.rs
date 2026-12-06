//! Expressions: GIFs through the server (`api/gif/GifController.ts`), saved media ("memes",
//! `api/favorite_meme/FavoriteMemeController.ts`) and a guild's emoji and stickers
//! (`api/guild/controllers/{GuildEmojiController,GuildStickerController}.ts`).
//!
//! A saved media item is sent by putting its id in `SendMessageRequest::favorite_meme_id`; there
//! is no endpoint of its own for that.

use fluxer_proto::models::SaveMemeRequest;
use fluxer_proto::{FavoriteMeme, Gif, GifFeatured, GuildEmoji, GuildSticker, Snowflake};
use reqwest::Method;
use serde::Serialize;

use crate::client::{ApiClient, Retry};
use crate::error::Result;

/// Body of `POST /gifs/register-share` (`GifRegisterShareRequest`), as the original's
/// `gifShareBody` writes it: `q` is always sent, empty when the GIF did not come from a search.
#[derive(Serialize)]
struct RegisterShare<'a> {
    id: &'a str,
    q: &'a str,
    locale: &'a str,
}

impl ApiClient {
    /// `GET /gifs/{what}?locale=…[&q=…]`: every GIF read carries the UI locale (for example
    /// `en-US`), as the original's `localizedQuery` does.
    async fn gifs_get<T: serde::de::DeserializeOwned>(
        &self,
        what: &str,
        q: Option<&str>,
        locale: &str,
    ) -> Result<T> {
        let mut request = self.request(Method::GET, self.api_url(&format!("/gifs/{what}")));
        if let Some(q) = q {
            request = request.query(&[("q", q)]);
        }
        let request = request.query(&[("locale", locale)]);
        self.execute_json(request, Retry::Once).await
    }

    /// `GET /gifs/featured`: the featured GIFs and the category tiles.
    pub async fn gifs_featured(&self, locale: &str) -> Result<GifFeatured> {
        self.gifs_get("featured", None, locale).await
    }

    /// `GET /gifs/trending`.
    pub async fn gifs_trending(&self, locale: &str) -> Result<Vec<Gif>> {
        self.gifs_get("trending", None, locale).await
    }

    /// `GET /gifs/search?q=`: `q` is 1–256 characters.
    pub async fn gifs_search(&self, q: &str, locale: &str) -> Result<Vec<Gif>> {
        self.gifs_get("search", Some(q), locale).await
    }

    /// `GET /gifs/suggest?q=`: search terms that complete `q`.
    pub async fn gifs_suggest(&self, q: &str, locale: &str) -> Result<Vec<String>> {
        self.gifs_get("suggest", Some(q), locale).await
    }

    /// `POST /gifs/register-share` (204): tells the provider a GIF was sent. `id` is the GIF's
    /// slug or id, `q` the search that found it (empty when none).
    pub async fn gif_register_share(&self, id: &str, q: &str, locale: &str) -> Result<()> {
        let request = self
            .request(Method::POST, self.api_url("/gifs/register-share"))
            .json(&RegisterShare { id, q, locale });
        self.execute_empty(request, Retry::Never).await
    }

    /// `GET /users/@me/memes`: the user's saved media.
    pub async fn memes(&self) -> Result<Vec<FavoriteMeme>> {
        let request = self.request(Method::GET, self.api_url("/users/@me/memes"));
        self.execute_json(request, Retry::Once).await
    }

    /// `POST /channels/{c}/messages/{m}/memes` (201): saves an attachment or an embed's media
    /// of a message ("Add to saved media"); the new item (it also arrives as
    /// `FAVORITE_MEME_CREATE`). The body carries `attachment_id` or `embed_index`, `name`, and
    /// `alt_text`/`tags` only when set (`MemeSchemas.ts:23-28`).
    pub async fn save_meme_from_message(
        &self,
        channel: Snowflake,
        message: Snowflake,
        req: &SaveMemeRequest,
    ) -> Result<FavoriteMeme> {
        let request = self
            .request(
                Method::POST,
                self.api_url(&format!("/channels/{channel}/messages/{message}/memes")),
            )
            .json(req);
        self.execute_json(request, Retry::Never).await
    }

    /// `DELETE /users/@me/memes/{id}` (204): also how a favourited attachment is unfavourited
    /// ("Removed from saved media").
    pub async fn delete_meme(&self, meme: Snowflake) -> Result<()> {
        let request = self.request(
            Method::DELETE,
            self.api_url(&format!("/users/@me/memes/{meme}")),
        );
        self.execute_empty(request, Retry::Never).await
    }

    /// `GET /guilds/{id}/emojis`: the guild's custom emoji (the uploader beside each is not
    /// read).
    pub async fn guild_emojis(&self, guild: Snowflake) -> Result<Vec<GuildEmoji>> {
        let request = self.request(
            Method::GET,
            self.api_url(&format!("/guilds/{guild}/emojis")),
        );
        self.execute_json(request, Retry::Once).await
    }

    /// `GET /guilds/{id}/stickers`: the guild's stickers.
    pub async fn guild_stickers(&self, guild: Snowflake) -> Result<Vec<GuildSticker>> {
        let request = self.request(
            Method::GET,
            self.api_url(&format!("/guilds/{guild}/stickers")),
        );
        self.execute_json(request, Retry::Once).await
    }
}
