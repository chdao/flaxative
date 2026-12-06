//! The current user, other users' profiles, the notes the user keeps on them
//! (`UserAccountController.ts:792-865`) and pinned DMs (`UserChannelController.ts:70-118`).

use fluxer_proto::models::{
    SudoVerification, UserNote, UserNotes, UserPatch, UserTagCheckResponse,
};
use fluxer_proto::{
    Channel, CreateDmRequest, Snowflake, UserPrivate, UserProfileQuery, UserProfileResponse,
};
use reqwest::Method;
use serde::Serialize;

use crate::client::{ApiClient, Retry, Sudo};
use crate::error::Result;

/// Body of a profile save (`UserUpdateWithVerificationRequest`,
/// `pkg/schema/src/domains/user/UserRequestSchemas.ts:63-129`): the patch's set members and,
/// when the server asked for it, the identity check's answer beside them.
#[derive(Serialize)]
struct ProfileUpdateBody<'a> {
    #[serde(flatten)]
    patch: &'a UserPatch,
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    sudo: Option<&'a SudoVerification>,
}

impl ApiClient {
    /// `GET /users/@me`: the signed-in user.
    pub async fn me(&self) -> Result<UserPrivate> {
        let request = self.request(Method::GET, self.api_url("/users/@me"));
        self.execute_json(request, Retry::Once).await
    }

    /// `PATCH /users/@me` with only the fields set in `patch` (`UserAccountController.ts:134-160`):
    /// returns the signed-in user as changed. Never retried: the caller decides.
    pub async fn patch_me(&self, patch: &UserPatch) -> Result<UserPrivate> {
        let request = self
            .request(Method::PATCH, self.api_url("/users/@me"))
            .json(patch);
        self.execute_json(request, Retry::Never).await
    }

    /// `PATCH /users/@me` for the profile (`UserAccountController.ts:134-169`): the members
    /// set in `patch` (absent is unchanged, `null` removes; images as given, a `data:` URI or
    /// bare base64) and the identity check's answer `sudo` merged into the same body, as
    /// [`ApiClient::update_guild`] merges it. Sudo-capable: a username change is refused with
    /// 403 `SUDO_MODE_REQUIRED` until the answer is given or the client holds a token
    /// ([`ApiClient::with_sudo_token`]). Returns the signed-in user as saved (`USER_UPDATE`
    /// follows) and the token the answer carried. Never retried: a 429 is
    /// [`ApiError::RateLimited`](crate::ApiError::RateLimited). A validation refusal naming
    /// fields is [`ApiError::Invalid`](crate::ApiError::Invalid) (Settings → Profile shows
    /// them under its fields, #1560).
    pub async fn update_profile(
        &self,
        patch: &UserPatch,
        sudo: Option<&SudoVerification>,
    ) -> Result<Sudo<UserPrivate>> {
        let request = self
            .sudo_request(Method::PATCH, self.api_url("/users/@me"))
            .json(&ProfileUpdateBody { patch, sudo });
        self.execute_sudo_form_json(request, Retry::Never).await
    }

    /// `POST /users/@me/profile-badges/preview` (#1095, `UserProfileCommands.previewBadges`):
    /// every badge the user holds with whether `req`'s settings hide it. Changes nothing on
    /// the server. Never repeated: a 429 is
    /// [`ApiError::RateLimited`](crate::ApiError::RateLimited).
    pub async fn preview_profile_badges(
        &self,
        req: &fluxer_proto::models::ProfileBadgePreviewRequest,
    ) -> Result<fluxer_proto::models::ProfileBadgePreview> {
        let request = self
            .request(
                Method::POST,
                self.api_url("/users/@me/profile-badges/preview"),
            )
            .json(req);
        self.execute_json(request, Retry::Never).await
    }

    /// `GET /users/check-tag?username=&discriminator=` (#1093,
    /// `check_username_tag_availability`): whether `username#discriminator` is taken.
    pub async fn check_tag(&self, username: &str, discriminator: &str) -> Result<bool> {
        let request = self
            .request(Method::GET, self.api_url("/users/check-tag"))
            .query(&[("username", username), ("discriminator", discriminator)]);
        let answer: UserTagCheckResponse = self.execute_json(request, Retry::Once).await?;
        Ok(answer.taken)
    }

    /// `GET /users/{id}/profile`: a user's profile, with the member and the per-guild
    /// profile when `query.guild_id` is a guild the user is in.
    pub async fn user_profile(
        &self,
        user: Snowflake,
        query: &UserProfileQuery,
    ) -> Result<UserProfileResponse> {
        let request = self
            .request(Method::GET, self.api_url(&format!("/users/{user}/profile")))
            .query(query);
        self.execute_json(request, Retry::Once).await
    }

    /// `POST /users/@me/channels` with `{recipient_id}`: the DM with that user, created if
    /// there is none yet.
    pub async fn create_dm(&self, recipient: Snowflake) -> Result<Channel> {
        let request = self
            .request(Method::POST, self.api_url("/users/@me/channels"))
            .json(&CreateDmRequest {
                recipient_id: recipient,
            });
        self.execute_json(request, Retry::Never).await
    }

    /// `GET /users/@me/notes/{id}`: the user's note on `user`. A user without a note is an
    /// `ApiError::Http` 404 (`UNKNOWN_USER`), as the server answers.
    pub async fn user_note(&self, user: Snowflake) -> Result<UserNote> {
        let request = self.request(
            Method::GET,
            self.api_url(&format!("/users/@me/notes/{user}")),
        );
        self.execute_json(request, Retry::Once).await
    }

    /// `GET /users/@me/notes`: every note the user keeps, by user id.
    pub async fn user_notes(&self) -> Result<UserNotes> {
        let request = self.request(Method::GET, self.api_url("/users/@me/notes"));
        self.execute_json(request, Retry::Once).await
    }

    /// `PUT /users/@me/notes/{id}` (204): writes the note on `user`; `None` or an empty note
    /// clears it. A `USER_NOTE_UPDATE` follows.
    pub async fn put_note(&self, user: Snowflake, note: &UserNote) -> Result<()> {
        let request = self
            .request(
                Method::PUT,
                self.api_url(&format!("/users/@me/notes/{user}")),
            )
            .json(note);
        self.execute_empty(request, Retry::Never).await
    }

    /// `PUT /users/@me/channels/{id}/pin` (204): pins a DM or group DM to the top of the
    /// list ("Pin DM").
    pub async fn pin_dm(&self, channel: Snowflake) -> Result<()> {
        let request = self.request(
            Method::PUT,
            self.api_url(&format!("/users/@me/channels/{channel}/pin")),
        );
        self.execute_empty(request, Retry::Never).await
    }

    /// `DELETE /users/@me/channels/{id}/pin` (204): "Unpin DM".
    pub async fn unpin_dm(&self, channel: Snowflake) -> Result<()> {
        let request = self.request(
            Method::DELETE,
            self.api_url(&format!("/users/@me/channels/{channel}/pin")),
        );
        self.execute_empty(request, Retry::Never).await
    }
}
