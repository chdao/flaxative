//! Member cosmetics (Member cosmetics spec §5.4; the fork's
//! `fluxer_api/src/api/cosmetics/CosmeticsController.ts` on `feature/member-cosmetics`): the
//! instance catalogue, a community's banners (list, upload, rename, delete), the banner and
//! font a member wears in one community or in all of them, the moderator reset and the
//! community blocklist.
//!
//! Transport only. The server advertises these routes with `features.member_cosmetics` in
//! discovery and `member_cosmetics` in READY's `gateway_features`; the caller sends none of
//! them for a session that did not advertise the feature (there is no probe). A refusal keeps
//! its code in [`ApiError::Http`](crate::ApiError::Http): `UNKNOWN_NAMEPLATE`,
//! `UNKNOWN_COSMETIC_FONT`, `MAX_GUILD_NAMEPLATES`, `NAMEPLATE_BLOCKED_IN_GUILD`,
//! `MISSING_PERMISSIONS`. A refused upload image (`INVALID_IMAGE_FORMAT`,
//! `NAMEPLATE_SOURCE_TOO_LARGE`, `NAMEPLATE_ANIMATION_TOO_LONG`,
//! `NAMEPLATE_TOO_LARGE_AFTER_CONVERSION`) arrives nested in a 400 `INVALID_FORM_BODY` and keeps
//! that code, with the server's message; a busy encoder is a 503.
//!
//! The reads wait once after a 429 and are sent again; the writes never are (a 429 surfaces as
//! [`ApiError::RateLimited`](crate::ApiError::RateLimited)).
//!
//! Personal name banners (personal name banners spec §5.7; the fork's
//! `feat-personal-nameplates`): the user's own banners, listed, uploaded, replaced and deleted
//! **by slot** (`/users/@me/nameplates/{slot}`, never a banner id: a path reaches the edge's
//! access logs next to the caller's address), and the user's own choices in one community.
//! The server advertises them with `features.personal_nameplates` and `personal_nameplates` in
//! READY's `gateway_features`; the caller sends none of them unless the current connection's
//! READY listed it. Refusals: `MAX_PERSONAL_NAMEPLATES` (400), `UNKNOWN_NAMEPLATE`,
//! `MISSING_PERMISSIONS` (limit 0, or the `no_personal_nameplates` trait), and a slot still
//! being deleted is a 503 `SERVICE_UNAVAILABLE` with `Retry-After`, which surfaces as
//! [`ApiError::Unavailable`](crate::ApiError::Unavailable) with the wait. None of these
//! exchanges is shown to the observer: they pair the account with its banners. The wear
//! routes (`set_member_cosmetics`, `set_cosmetics_everywhere`) and every member object stay
//! observed for the community fields; the recorder (`apps/flaxative/src/record.rs`) replaces
//! `personal_nameplate_id` and the id and hash of any `personal: true` banner.

use fluxer_proto::Snowflake;
use fluxer_proto::models::{
    CosmeticsCatalogue, EverywhereAccepted, GuildMember, MyGuildCosmetics, Nameplate,
    NameplateBlocklist, NameplateCreate, NameplateRename, PersonalNameplate, PersonalNameplates,
    PersonalUpload, ResetCosmetics, SetCosmetics,
};
use reqwest::Method;

use crate::client::{ApiClient, Retry};
use crate::error::Result;

impl ApiClient {
    /// `GET /cosmetics/catalogue`: the instance banners and fonts anyone may wear, and the
    /// default community banner limits. Fetched when a picker opens or an unknown font id is
    /// met, never as a capability probe.
    pub async fn cosmetics_catalogue(&self) -> Result<CosmeticsCatalogue> {
        let request = self.request(Method::GET, self.api_url("/cosmetics/catalogue"));
        self.execute_json(request, Retry::Once).await
    }

    /// `GET /guilds/{g}/nameplates`: every banner the community owns, with its uploader and
    /// how many memberships wear it. Members only.
    pub async fn guild_nameplates(&self, guild: Snowflake) -> Result<Vec<Nameplate>> {
        let request = self.request(
            Method::GET,
            self.api_url(&format!("/guilds/{guild}/nameplates")),
        );
        self.execute_json(request, Retry::Once).await
    }

    /// `POST /guilds/{g}/nameplates` `{name, image}`: uploads a banner and returns it. The
    /// caller builds the image's `data:` URI (`admin_rt::image_data_uri`). The image is user
    /// data, so the exchange bypasses the observer. Needs the create-expressions permission.
    pub async fn create_guild_nameplate(
        &self,
        guild: Snowflake,
        req: &NameplateCreate,
    ) -> Result<Nameplate> {
        let api = self.unobserved();
        let request = api
            .request(
                Method::POST,
                api.api_url(&format!("/guilds/{guild}/nameplates")),
            )
            .json(req);
        api.execute_json(request, Retry::Never).await
    }

    /// `PATCH /guilds/{g}/nameplates/{id}` `{name}`: renames a banner (the image cannot
    /// change) and returns it.
    pub async fn rename_guild_nameplate(
        &self,
        guild: Snowflake,
        nameplate: Snowflake,
        req: &NameplateRename,
    ) -> Result<Nameplate> {
        let request = self
            .request(
                Method::PATCH,
                self.api_url(&format!("/guilds/{guild}/nameplates/{nameplate}")),
            )
            .json(req);
        self.execute_json(request, Retry::Never).await
    }

    /// `DELETE /guilds/{g}/nameplates/{id}` (204): deletes a banner; its wearers lose it.
    pub async fn delete_guild_nameplate(
        &self,
        guild: Snowflake,
        nameplate: Snowflake,
    ) -> Result<()> {
        let request = self.request(
            Method::DELETE,
            self.api_url(&format!("/guilds/{guild}/nameplates/{nameplate}")),
        );
        self.execute_empty(request, Retry::Never).await
    }

    /// `PUT /guilds/{g}/members/@me/cosmetics`: the banner and font the caller wears in this
    /// community (a kept field is left out, a cleared one is `null`); the member as saved.
    pub async fn set_member_cosmetics(
        &self,
        guild: Snowflake,
        req: &SetCosmetics,
    ) -> Result<GuildMember> {
        let request = self
            .request(
                Method::PUT,
                self.api_url(&format!("/guilds/{guild}/members/@me/cosmetics")),
            )
            .json(req);
        self.execute_json(request, Retry::Never).await
    }

    /// `PUT /users/@me/cosmetics/everywhere` (202): the same choice for every community the
    /// caller is in now, applied by a server job shortly after the answer; how many
    /// communities it goes to and how many block the banner.
    pub async fn set_cosmetics_everywhere(&self, req: &SetCosmetics) -> Result<EverywhereAccepted> {
        let request = self
            .request(Method::PUT, self.api_url("/users/@me/cosmetics/everywhere"))
            .json(req);
        self.execute_json(request, Retry::Never).await
    }

    /// `DELETE /guilds/{g}/members/{u}/cosmetics` (204) `{nameplate?: true, name_font?:
    /// true}`: a moderator takes the banner, the font or both off a member. Needs the
    /// manage-nicknames permission and a role above the member.
    ///
    /// The server reads an empty body as "remove both", so a reset that removes nothing
    /// ([`ResetCosmetics::removes_nothing`]) is not sent: it fails as
    /// [`ApiError::Transport`](crate::ApiError::Transport) (a request that could not be built).
    pub async fn reset_member_cosmetics(
        &self,
        guild: Snowflake,
        user: Snowflake,
        req: &ResetCosmetics,
    ) -> Result<()> {
        // `ResetCosmetics` refuses to serialise when it removes nothing; reqwest keeps that
        // error and returns it from `send` without opening a connection.
        let request = self
            .request(
                Method::DELETE,
                self.api_url(&format!("/guilds/{guild}/members/{user}/cosmetics")),
            )
            .json(req);
        self.execute_empty(request, Retry::Never).await
    }

    /// `GET /guilds/{g}/nameplate-blocklist`: the banners from other communities this one
    /// refuses. Needs the manage-guild permission.
    pub async fn nameplate_blocklist(&self, guild: Snowflake) -> Result<NameplateBlocklist> {
        let request = self.request(
            Method::GET,
            self.api_url(&format!("/guilds/{guild}/nameplate-blocklist")),
        );
        self.execute_json(request, Retry::Once).await
    }

    /// `PUT /guilds/{g}/nameplate-blocklist`: replaces the whole list (at most
    /// [`NameplateBlocklist::MAX_IDS`]); the list as saved. Wearers of a newly blocked
    /// banner lose it here.
    pub async fn set_nameplate_blocklist(
        &self,
        guild: Snowflake,
        req: &NameplateBlocklist,
    ) -> Result<NameplateBlocklist> {
        let request = self
            .request(
                Method::PUT,
                self.api_url(&format!("/guilds/{guild}/nameplate-blocklist")),
            )
            .json(req);
        self.execute_json(request, Retry::Never).await
    }

    /// `GET /users/@me/nameplates`: the user's own banners in slot order (empty slots and
    /// banners being deleted left out) and their limits. Fetched when a picker opens and after
    /// every upload, replace or delete answer.
    pub async fn personal_nameplates(&self) -> Result<PersonalNameplates> {
        let api = self.unobserved();
        let request = api.request(Method::GET, api.api_url("/users/@me/nameplates"));
        // Never re-sent after a 429 here: the re-send would leave outside the core's
        // capability gate, which may have closed during the wait; the store asks again.
        api.execute_json(request, Retry::Never).await
    }

    /// `POST /users/@me/nameplates` `{image}`: uploads a banner into the lowest free slot and
    /// returns it (a slot emptied earlier keeps its id). The caller builds the `data:` URI.
    /// Limited to 5 uploads and replaces per 10 minutes by the server.
    pub async fn upload_personal_nameplate(
        &self,
        req: &PersonalUpload,
    ) -> Result<PersonalNameplate> {
        let api = self.unobserved();
        let request = api
            .request(Method::POST, api.api_url("/users/@me/nameplates"))
            .json(req);
        api.execute_json(request, Retry::Never).await
    }

    /// [`ApiClient::upload_personal_nameplate`] with the body's progress reported to
    /// `progress` (`(bytes sent, bytes in total)` of the JSON body; #1546).
    pub async fn upload_personal_nameplate_with_progress(
        &self,
        req: &PersonalUpload,
        progress: crate::Progress,
    ) -> Result<PersonalNameplate> {
        let api = self.unobserved();
        let request = api.request(Method::POST, api.api_url("/users/@me/nameplates"));
        api.send_json_with_progress(request, req, progress).await
    }

    /// [`ApiClient::replace_personal_nameplate`] with the body's progress reported to
    /// `progress`, as [`ApiClient::upload_personal_nameplate_with_progress`].
    pub async fn replace_personal_nameplate_with_progress(
        &self,
        slot: u8,
        req: &PersonalUpload,
        progress: crate::Progress,
    ) -> Result<PersonalNameplate> {
        let api = self.unobserved();
        let request = api.request(
            Method::PUT,
            api.api_url(&format!("/users/@me/nameplates/{slot}")),
        );
        api.send_json_with_progress(request, req, progress).await
    }

    /// `request` with `body` as its JSON, sent once, its progress reported; the answer read as
    /// JSON.
    async fn send_json_with_progress<B: serde::Serialize, T: serde::de::DeserializeOwned>(
        &self,
        request: reqwest::RequestBuilder,
        body: &B,
        progress: crate::Progress,
    ) -> Result<T> {
        let bytes = serde_json::to_vec(body)?;
        let length = bytes.len();
        let (body, counter) = crate::uploads::counted_json(bytes, progress);
        let request = request
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .header(reqwest::header::CONTENT_LENGTH, length)
            .body(body);
        let answer = self.execute_json(request, Retry::Never).await?;
        counter.finish();
        Ok(answer)
    }

    /// `PUT /users/@me/nameplates/{slot}` `{image}`: replaces the picture of the banner in the
    /// caller's `slot`; the banner keeps its id and gets a new `asset`.
    pub async fn replace_personal_nameplate(
        &self,
        slot: u8,
        req: &PersonalUpload,
    ) -> Result<PersonalNameplate> {
        let api = self.unobserved();
        let request = api
            .request(
                Method::PUT,
                api.api_url(&format!("/users/@me/nameplates/{slot}")),
            )
            .json(req);
        api.execute_json(request, Retry::Never).await
    }

    /// `DELETE /users/@me/nameplates/{slot}` (204): deletes the banner in the caller's `slot`;
    /// it comes off in every community. Allowed even at a limit of 0.
    pub async fn delete_personal_nameplate(&self, slot: u8) -> Result<()> {
        let api = self.unobserved();
        let request = api.request(
            Method::DELETE,
            api.api_url(&format!("/users/@me/nameplates/{slot}")),
        );
        api.execute_empty(request, Retry::Never).await
    }

    /// `GET /guilds/{g}/members/@me/cosmetics`: the caller's own choices in this community
    /// (the fallback banner, the personal one, the font) and whether a personal banner is
    /// displayed there, which the member object cannot tell.
    pub async fn my_guild_cosmetics(&self, guild: Snowflake) -> Result<MyGuildCosmetics> {
        let api = self.unobserved();
        let request = api.request(
            Method::GET,
            api.api_url(&format!("/guilds/{guild}/members/@me/cosmetics")),
        );
        // Not re-sent after a 429, as `personal_nameplates`.
        api.execute_json(request, Retry::Never).await
    }
}
