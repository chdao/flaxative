//! The account routes of the Account and Privacy tabs (Settings spec §8.2, §8.3, §8.6, §9.5):
//! password change, recovery kit, disable and delete, the voice activity default.
//!
//! Server: `api/user/controllers/UserAccountController.ts` (password, disable, delete, voice
//! activity) and `UserAuthController.ts:150-197` (recovery kit), as the fork's vendored OpenAPI
//! document gives them.
//!
//! Every call of this module and of `sessions`, `mfa`, `authorizations` and `data_requests`:
//! - is sent once: a 429 is [`ApiError::RateLimited`](crate::ApiError::RateLimited), never
//!   slept on and sent again;
//! - is not shown to the observer (`--record`): its bodies carry passwords, codes, keys,
//!   tokens, session lists, application names or export links;
//! - decodes its answer through [`decode`], whose error names no value of the body.
//!
//! The sudo-capable ones carry the identity check's token when the client holds one
//! ([`ApiClient::with_sudo_token`]), take its answer merged into their body, and report the
//! token their answer carried in [`Sudo::token`].

use fluxer_proto::UserPrivate;
use fluxer_proto::errors::validation;
use fluxer_proto::models::{
    AccountDeleteResponse, PasswordChangeRequest, PasswordChangeResponse, RecoveryKit,
    RecoveryKitStatus, SudoVerification, VoiceActivitySharingRequest,
};
use reqwest::{Method, RequestBuilder};
use serde::de::{DeserializeOwned, Error as _};

use crate::client::{ApiClient, Retry, Sudo};
use crate::error::{ApiError, Result};

/// Validation codes of these routes that arrive nested in a 400 `INVALID_FORM_BODY` and are
/// lifted out as the error's own code ([`ApiError::code`]): a wrong authenticator or backup
/// code on the TOTP routes (path `code`; not the identity check's failure), and a second change
/// of the voice activity default within 24 hours.
pub(crate) const ACCOUNT_VALIDATION_CODES: [&str; 2] = [
    validation::INVALID_CODE,
    validation::VOICE_ACTIVITY_SHARING_ON_COOLDOWN,
];

/// `body` as `T`. A body of the wrong shape is [`ApiError::Decode`] with a message that says
/// only that, and where: `serde_json`'s own message quotes the value it could not read, which
/// here may be a token, a key, a code or an address.
pub(crate) fn decode<T: DeserializeOwned>(body: &[u8]) -> Result<T> {
    serde_json::from_slice(body).map_err(|error| {
        ApiError::Decode(serde_json::Error::custom(format!(
            "the answer is not the expected JSON (line {}, column {})",
            error.line(),
            error.column()
        )))
    })
}

impl ApiClient {
    /// Sends `request` once, unobserved, and decodes the answer with [`decode`].
    pub(crate) async fn quiet_json<T: DeserializeOwned>(
        &self,
        request: RequestBuilder,
    ) -> Result<T> {
        let body = self.unobserved().execute(request, Retry::Never).await?;
        decode(&body)
    }

    /// Sends `request` once, unobserved; the answer's body is not read.
    pub(crate) async fn quiet_empty(&self, request: RequestBuilder) -> Result<()> {
        self.unobserved().execute_empty(request, Retry::Never).await
    }

    /// Sends a sudo-capable `request` once, unobserved: the answer decoded with [`decode`],
    /// and the identity check's token it carried.
    pub(crate) async fn quiet_sudo_json<T: DeserializeOwned>(
        &self,
        request: RequestBuilder,
    ) -> Result<Sudo<T>> {
        let answer = self
            .unobserved()
            .execute_sudo_body(request, Retry::Never)
            .await?;
        Ok(Sudo {
            value: decode(&answer.value)?,
            token: answer.token,
        })
    }

    /// Sends a sudo-capable `request` once, unobserved: the identity check's token the answer
    /// carried; the body is not read.
    pub(crate) async fn quiet_sudo_empty(&self, request: RequestBuilder) -> Result<Sudo<()>> {
        self.unobserved()
            .execute_sudo_empty(request, Retry::Never)
            .await
    }

    /// `POST /users/@me/password` (username instance, `UserAccountController.ts:565-604`),
    /// sudo-capable: `{new_password}` and the identity check's answer. The server ends every
    /// other session, deletes the recovery kit and answers the new session's token, which the
    /// caller must put in place of the old one everywhere (Settings spec §8.2). This route
    /// never answers with a sudo token.
    pub async fn change_password(
        &self,
        req: &PasswordChangeRequest,
    ) -> Result<Sudo<PasswordChangeResponse>> {
        let request = self
            .sudo_request(Method::POST, self.api_url("/users/@me/password"))
            .json(req);
        self.quiet_sudo_json(request).await
    }

    /// `GET /users/@me/recovery-kit`: whether the account has a recovery kit, and since when.
    pub async fn recovery_kit_status(&self) -> Result<RecoveryKitStatus> {
        let request = self.request(Method::GET, self.api_url("/users/@me/recovery-kit"));
        self.quiet_json(request).await
    }

    /// `POST /users/@me/recovery-kit`, sudo-capable (`{}` on a first try): a new recovery kit,
    /// replacing any earlier one. The key exists only in this answer.
    pub async fn create_recovery_kit(&self, sudo: &SudoVerification) -> Result<Sudo<RecoveryKit>> {
        let request = self
            .sudo_request(Method::POST, self.api_url("/users/@me/recovery-kit"))
            .json(sudo);
        self.quiet_sudo_json(request).await
    }

    /// `POST /users/@me/disable` (204), sudo-capable: disables the account and revokes every
    /// session; the caller then behaves as after "Log out". Never answers with a sudo token.
    pub async fn disable_account(&self, sudo: &SudoVerification) -> Result<Sudo<()>> {
        let request = self
            .sudo_request(Method::POST, self.api_url("/users/@me/disable"))
            .json(sudo);
        self.quiet_sudo_empty(request).await
    }

    /// `POST /users/@me/delete`, sudo-capable: schedules the account's deletion and revokes
    /// every session. Refused with `USER_OWNS_GUILDS` while the user owns a community. The fork
    /// the instance runs answers 204 with no body, read as `AccountDeleteResponse::default()`;
    /// the upstream server answers `{pending_deletion_at}`.
    pub async fn delete_account(
        &self,
        sudo: &SudoVerification,
    ) -> Result<Sudo<AccountDeleteResponse>> {
        let request = self
            .sudo_request(Method::POST, self.api_url("/users/@me/delete"))
            .json(sudo);
        let answer = self
            .unobserved()
            .execute_sudo_body(request, Retry::Never)
            .await?;
        let value = if answer.value.iter().all(u8::is_ascii_whitespace) {
            AccountDeleteResponse::default()
        } else {
            decode(&answer.value)?
        };
        Ok(Sudo {
            value,
            token: answer.token,
        })
    }

    /// `PUT /users/@me/settings/voice-activity-sharing` with `{share_voice_activity}`: the
    /// default for every friend, at most once per 24 hours (a second change is refused with
    /// code `VOICE_ACTIVITY_SHARING_ON_COOLDOWN`). Answers the signed-in user as changed.
    pub async fn set_voice_activity_sharing(
        &self,
        req: &VoiceActivitySharingRequest,
    ) -> Result<UserPrivate> {
        let request = self
            .request(
                Method::PUT,
                self.api_url("/users/@me/settings/voice-activity-sharing"),
            )
            .json(req);
        self.quiet_json(request).await
    }
}
