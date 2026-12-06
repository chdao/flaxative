//! Voice endpoints that are not the soundboard: entrance sounds (playing one, and the
//! library: list, upload, rename, delete, per-scope selection), DM calls, voice regions.
//!
//! Joining a voice channel or a call is not here: that is op 4 on the gateway, answered by
//! `VOICE_SERVER_UPDATE`.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use fluxer_proto::{
    CallEligibility, CallRingRequest, EntranceSound, EntranceSoundLibrary,
    EntranceSoundPlayRequest, EntranceSoundRenameRequest, EntranceSoundScope,
    EntranceSoundSelectionRequest, EntranceSoundUploadRequest, RtcRegion, Snowflake,
};
use reqwest::Method;

use crate::client::{ApiClient, Retry};
use crate::error::Result;

/// The validation codes the server's `EntranceSoundService` throws
/// (`fluxer_api/src/api/user/entrance_sound/EntranceSoundService.ts:95-145`). They arrive
/// nested in a 400 `INVALID_FORM_BODY` (`errors[].code`); [`ApiError::Http`] carries them as
/// its `code`, with the entry's message.
///
/// [`ApiError::Http`]: crate::ApiError::Http
pub(crate) const ENTRANCE_SOUND_VALIDATION_CODES: [&str; 4] = [
    "ENTRANCE_SOUND_QUOTA_REACHED",
    "ENTRANCE_SOUND_SIZE_EXCEEDS_LIMIT",
    "ENTRANCE_SOUND_DURATION_EXCEEDS_LIMIT",
    "ENTRANCE_SOUND_INVALID_FORMAT",
];

impl ApiClient {
    /// `POST /voice/channels/{id}/entrance-sound` (204): asks the server to tell everyone else
    /// in the voice channel to play the caller's entrance sound `sound`. The caller must
    /// already be connected to the channel. Limited to 3 per 30 s; a 429 is not repeated.
    pub async fn post_entrance_sound(&self, channel: Snowflake, sound: Snowflake) -> Result<()> {
        let request = self
            .request(
                Method::POST,
                self.api_url(&format!("/voice/channels/{channel}/entrance-sound")),
            )
            .json(&EntranceSoundPlayRequest { sound_id: sound });
        self.execute_empty(request, Retry::Never).await
    }

    /// `GET /users/@me/entrance-sounds`: the caller's uploaded entrance sounds and which one
    /// is selected for which scope.
    pub async fn entrance_sounds(&self) -> Result<EntranceSoundLibrary> {
        let request = self.request(Method::GET, self.api_url("/users/@me/entrance-sounds"));
        self.execute_json(request, Retry::Once).await
    }

    /// `POST /users/@me/entrance-sounds` (201): adds `audio` (the file as it is, at most
    /// 1 MiB, 100 ms to 5.2 s, MP3, OGG, M4A or WAV; the server checks all of it) to the
    /// caller's library as `name` (1 to 32 characters) and returns it. The file goes out as
    /// bare base64. The exchange is not shown to the observer: its body is the user's file.
    ///
    /// A refusal of the file or of a ninth sound is [`ApiError::Http`] with status 400 and
    /// the server's code (`ENTRANCE_SOUND_QUOTA_REACHED`, `ENTRANCE_SOUND_SIZE_EXCEEDS_LIMIT`,
    /// `ENTRANCE_SOUND_DURATION_EXCEEDS_LIMIT`, `ENTRANCE_SOUND_INVALID_FORMAT`).
    ///
    /// [`ApiError::Http`]: crate::ApiError::Http
    pub async fn upload_entrance_sound(&self, name: &str, audio: &[u8]) -> Result<EntranceSound> {
        let body = EntranceSoundUploadRequest {
            name: name.to_owned(),
            audio: STANDARD.encode(audio),
        };
        let request = self
            .request(Method::POST, self.api_url("/users/@me/entrance-sounds"))
            .json(&body);
        self.unobserved().execute_json(request, Retry::Never).await
    }

    /// `PATCH /users/@me/entrance-sounds/{id}`: renames one of the caller's entrance sounds
    /// and returns it as it is now.
    pub async fn rename_entrance_sound(
        &self,
        sound: Snowflake,
        name: &str,
    ) -> Result<EntranceSound> {
        let request = self
            .request(
                Method::PATCH,
                self.api_url(&format!("/users/@me/entrance-sounds/{sound}")),
            )
            .json(&EntranceSoundRenameRequest {
                name: name.to_owned(),
            });
        self.execute_json(request, Retry::Never).await
    }

    /// `DELETE /users/@me/entrance-sounds/{id}` (204): removes the sound and every selection
    /// that pointed at it.
    pub async fn delete_entrance_sound(&self, sound: Snowflake) -> Result<()> {
        let request = self.request(
            Method::DELETE,
            self.api_url(&format!("/users/@me/entrance-sounds/{sound}")),
        );
        self.execute_empty(request, Retry::Never).await
    }

    /// `PUT /users/@me/entrance-sound-selections` (204): plays `sound` on joining a voice
    /// channel of `scope`; `None` clears the scope (sent as `"sound_id": null`).
    pub async fn set_entrance_sound_selection(
        &self,
        scope: &EntranceSoundScope,
        sound: Option<Snowflake>,
    ) -> Result<()> {
        let request = self
            .request(
                Method::PUT,
                self.api_url("/users/@me/entrance-sound-selections"),
            )
            .json(&EntranceSoundSelectionRequest {
                scope_id: scope.id(),
                sound_id: sound,
            });
        self.execute_empty(request, Retry::Never).await
    }

    /// `GET /channels/{id}/call`: whether the caller may ring the DM's recipients, and
    /// whether the call should be joined without ringing.
    pub async fn call_eligibility(&self, channel: Snowflake) -> Result<CallEligibility> {
        let request = self.request(
            Method::GET,
            self.api_url(&format!("/channels/{channel}/call")),
        );
        self.execute_json(request, Retry::Once).await
    }

    /// `POST /channels/{id}/call/ring` (204): rings `recipients`, or every recipient of the DM
    /// when `None`. Limited to 5 per 10 s per channel; a 429 is not repeated.
    pub async fn ring(&self, channel: Snowflake, recipients: Option<&[Snowflake]>) -> Result<()> {
        self.call_ring_request(channel, "ring", recipients).await
    }

    /// `POST /channels/{id}/call/stop-ringing` (204): stops ringing `recipients`, or everyone
    /// when `None`. A recipient declining an incoming call sends it with their own id.
    pub async fn stop_ringing(
        &self,
        channel: Snowflake,
        recipients: Option<&[Snowflake]>,
    ) -> Result<()> {
        self.call_ring_request(channel, "stop-ringing", recipients)
            .await
    }

    /// `POST /channels/{id}/call/end` (204): ends the call for everyone.
    pub async fn end_call(&self, channel: Snowflake) -> Result<()> {
        let request = self.request(
            Method::POST,
            self.api_url(&format!("/channels/{channel}/call/end")),
        );
        self.execute_empty(request, Retry::Never).await
    }

    /// `GET /channels/{id}/rtc-regions`: the voice regions the channel's call can use.
    pub async fn rtc_regions(&self, channel: Snowflake) -> Result<Vec<RtcRegion>> {
        let request = self.request(
            Method::GET,
            self.api_url(&format!("/channels/{channel}/rtc-regions")),
        );
        self.execute_json(request, Retry::Once).await
    }

    /// `ring` and `stop-ringing` take the same body; the server validates a JSON object even
    /// when it is empty.
    async fn call_ring_request(
        &self,
        channel: Snowflake,
        action: &str,
        recipients: Option<&[Snowflake]>,
    ) -> Result<()> {
        let request = self
            .request(
                Method::POST,
                self.api_url(&format!("/channels/{channel}/call/{action}")),
            )
            .json(&CallRingRequest {
                recipients: recipients.map(<[Snowflake]>::to_vec),
            });
        self.execute_empty(request, Retry::Never).await
    }
}
