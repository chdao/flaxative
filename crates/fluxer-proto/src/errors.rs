//! The API's error answers: the `{code, message, errors?}` body every refusal carries
//! (`fork:packages/errors/src/FluxerError.ts:50-56`, `ValidationError.ts:32-44`) and the
//! codes the client maps to its own strings (`fork:packages/constants/src/ApiErrorCodes.ts`,
//! `ValidationErrorCodes.ts`).
//!
//! The codes are plain `&str` constants: the server may send codes this client does not know,
//! so a code is matched, never parsed into a closed enum.

use serde::{Deserialize, Serialize};

use crate::lenient::lenient_vec;

/// The JSON body of a non-success answer.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApiErrorBody {
    /// An `APIErrorCode` (`ApiErrorCodes.ts`), e.g. [`UNKNOWN_INVITE`].
    #[serde(default)]
    pub code: String,
    /// The server's text, localised for the request; the client shows its own strings.
    #[serde(default)]
    pub message: String,
    /// Per-field errors of an [`INVALID_FORM_BODY`] answer, whose own `code` is a
    /// [`validation`] code. Entries that do not parse are dropped.
    #[serde(
        default,
        deserialize_with = "lenient_vec",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub errors: Vec<ApiFieldError>,
}

/// One entry of [`ApiErrorBody::errors`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApiFieldError {
    /// The request field, dotted (`guild_id`, `read_states.0.message_id`).
    #[serde(default)]
    pub path: String,
    /// A [`validation`] code; absent on errors built from a plain message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    #[serde(default)]
    pub message: String,
}

/// The request fields whose validation error means the identity check failed (a wrong
/// password or code), so the client asks again (`RestTransport.ts`,
/// `SUDO_VERIFICATION_ERROR_FIELDS`).
pub const SUDO_VERIFICATION_FIELDS: [&str; 5] = [
    "password",
    "mfa_method",
    "mfa_code",
    "webauthn_response",
    "webauthn_challenge",
];

impl ApiErrorBody {
    /// The `(path, message)` of each field error, in the server's order.
    #[must_use]
    pub fn field_errors(&self) -> Vec<(&str, &str)> {
        self.errors
            .iter()
            .map(|error| (error.path.as_str(), error.message.as_str()))
            .collect()
    }

    /// Whether this is an [`INVALID_FORM_BODY`] naming one of the
    /// [`SUDO_VERIFICATION_FIELDS`]: the password or code given to the identity check was
    /// wrong (`RestTransport.ts` `isSudoVerificationFailure`; the HTTP status, 400, is the
    /// caller's to check).
    #[must_use]
    pub fn is_sudo_verification_failure(&self) -> bool {
        self.code == INVALID_FORM_BODY
            && self
                .errors
                .iter()
                .any(|error| SUDO_VERIFICATION_FIELDS.contains(&error.path.as_str()))
    }

    /// Whether the body carries `code`, at the top or in one of its field errors (the server
    /// wraps validation codes such as [`validation::CANNOT_LEAVE_GUILD_AS_OWNER`] in
    /// [`INVALID_FORM_BODY`]).
    #[must_use]
    pub fn has_code(&self, code: &str) -> bool {
        self.code == code
            || self
                .errors
                .iter()
                .any(|error| error.code.as_deref() == Some(code))
    }
}

macro_rules! api_error_codes {
    ($($(#[$doc:meta])* $name:ident),* $(,)?) => {
        $(
            $(#[$doc])*
            pub const $name: &str = stringify!($name);
        )*

        /// Every API error code this module names, for the contract test against the vendored
        /// OpenAPI document's `APIErrorCode`.
        pub const API_ERROR_CODES: &[&str] = &[$($name),*];
    };
}

api_error_codes! {
    // Friends and blocks (spec §3.5; `RelationshipActionUtils.tsx`, `AddFriendForm.tsx`).
    /// No account has that username and tag.
    NO_USERS_WITH_FLUXERTAG_EXIST,
    /// The tag is missing or malformed: "Enter a valid username (Username#0000)."
    DISCRIMINATOR_REQUIRED,
    ALREADY_FRIENDS,
    BOTS_CANNOT_SEND_FRIEND_REQUESTS,
    CANNOT_SEND_FRIEND_REQUEST_TO_BLOCKED_USER,
    CANNOT_SEND_FRIEND_REQUEST_TO_SELF,
    CANNOT_BLOCK_SYSTEM_USER,
    FRIEND_REQUEST_BLOCKED,
    FRIEND_REQUEST_EMAIL_VERIFICATION_REQUIRED,
    FRIENDS_DISABLED,
    MAX_FRIENDS,
    UNCLAIMED_ACCOUNT_CANNOT_ACCEPT_FRIEND_REQUESTS,
    UNCLAIMED_ACCOUNT_CANNOT_SEND_FRIEND_REQUESTS,
    UNKNOWN_USER,
    // Invites and guild membership (spec §3.6; `InviteCommands.tsx:110-183`).
    UNKNOWN_INVITE,
    INVITES_DISABLED,
    MAX_GUILD_MEMBERS,
    MAX_GUILDS,
    MAX_INVITES,
    MAX_GROUP_DM_RECIPIENTS,
    USER_BANNED_FROM_GUILD,
    USER_IP_BANNED_FROM_GUILD,
    TEMPORARY_INVITE_REQUIRES_PRESENCE,
    UNCLAIMED_ACCOUNT_CANNOT_JOIN_GROUP_DMS,
    UNCLAIMED_ACCOUNT_CANNOT_CREATE_GUILDS,
    GUILD_CREATION_EMAIL_VERIFICATION_REQUIRED,
    UNKNOWN_GUILD,
    /// "Delete my messages" on leave needs sudo verification (spec §17 Q11).
    SUDO_MODE_REQUIRED,
    // Reports (spec §3.12; `ReportFlowCommands.ts`).
    REPORT_FLOW_OUTDATED,
    INVALID_REPORT_FLOW_ANSWERS,
    REPORT_BANNED,
    REPORT_EMAIL_VERIFICATION_REQUIRED,
    UNCLAIMED_ACCOUNT_CANNOT_SUBMIT_REPORTS,
    CANNOT_REPORT_OWN_MESSAGE,
    UNKNOWN_MESSAGE,
    // Voice moderation (spec §3.8; #134).
    USER_NOT_IN_VOICE,
    MISSING_PERMISSIONS,
    // Saved media (spec §3.9).
    MAX_FAVORITE_MEMES,
    // Creating channels (#663; `ChannelOperationsService.ts`, `createChannel`).
    MAX_GUILD_CHANNELS,
    MAX_CATEGORY_CHANNELS,
    // Server administration (spec §5).
    /// The identity check needs a second factor (authenticator, passkey, backup code).
    SUDO_SECOND_FACTOR_REQUIRED,
    /// The action needs two-factor authentication on the account (the community requires it
    /// for moderators, `GuildMfaEnforcement.ts`).
    TWO_FACTOR_REQUIRED,
    /// "This resource is being modified. Please try again shortly."
    RESOURCE_LOCKED,
    MAX_GUILD_ROLES,
    UNKNOWN_ROLE,
    UNKNOWN_MEMBER,
    // Profile (Profile spec §5.2): top-level codes with their own message.
    /// A display name, pronouns or bio hit the instance's blocklist (HTTP 403).
    CONTENT_BLOCKED,
    /// The account is limited ("Messaging is paused on your account.").
    ACCOUNT_LIMITED,
    // Shared.
    /// The body failed validation; the codes are in [`ApiErrorBody::errors`].
    INVALID_FORM_BODY,
    FEATURE_TEMPORARILY_DISABLED,
    // User settings (Settings spec §8, §9).
    /// `POST /users/@me/delete` while the user owns a community (`UserOwnsGuildsError`).
    USER_OWNS_GUILDS,
    /// `POST /users/@me/mfa/totp/enable` with an authenticator already on
    /// (`MfaNotDisabledError`). Turning it off without one is [`TWO_FACTOR_REQUIRED`].
    TWO_FA_ALREADY_ENABLED,
    /// Rename or delete of a passkey that no longer exists.
    UNKNOWN_WEBAUTHN_CREDENTIAL,
    /// The export named in `GET /users/@me/harvest/{id}/download` does not exist.
    UNKNOWN_HARVEST,
    /// The export is not finished yet.
    HARVEST_NOT_READY,
    /// The export's download expired.
    HARVEST_EXPIRED,
    /// The export failed.
    HARVEST_FAILED,
}

/// Validation codes (`fork:packages/constants/src/ValidationErrorCodes.ts`): they arrive in
/// [`ApiErrorBody::errors`] of an [`INVALID_FORM_BODY`] answer.
pub mod validation {
    /// `DELETE /users/@me/guilds/{id}` by the owner (`GuildMemberOperationsService.ts:547`).
    pub const CANNOT_LEAVE_GUILD_AS_OWNER: &str = "CANNOT_LEAVE_GUILD_AS_OWNER";

    // Server administration (spec §5).
    /// `DELETE /guilds/{g}/bans/{u}` for someone who is not banned (path `user_id`).
    pub const USER_IS_NOT_BANNED: &str = "USER_IS_NOT_BANNED";
    /// A feature name the guild PATCH may not add or remove.
    pub const GUILD_FEATURE_NOT_TOGGLEABLE: &str = "GUILD_FEATURE_NOT_TOGGLEABLE";
    /// A role reorder that moves @everyone.
    pub const CANNOT_REORDER_EVERYONE_ROLE: &str = "CANNOT_REORDER_EVERYONE_ROLE";
    /// A timeout more than 365 days away.
    pub const TIMEOUT_CANNOT_EXCEED_365_DAYS: &str = "TIMEOUT_CANNOT_EXCEED_365_DAYS";
    /// Requiring 2FA for moderators while the owner has none.
    pub const MUST_ENABLE_2FA_BEFORE_REQUIRING_FOR_MODS: &str =
        "MUST_ENABLE_2FA_BEFORE_REQUIRING_FOR_MODS";
    /// The identity check's password was wrong (path `password`).
    pub const INVALID_PASSWORD: &str = "INVALID_PASSWORD";
    /// The identity check's authenticator code was wrong (path `mfa_code`).
    pub const INVALID_MFA_CODE: &str = "INVALID_MFA_CODE";
    /// A registration's date of birth under the instance's minimum age (path
    /// `date_of_birth`, `AuthRegistration.ts`; #1352).
    pub const MUST_BE_MINIMUM_AGE: &str = "MUST_BE_MINIMUM_AGE";

    // Profile (Profile spec §5.1, `UserAccountProfileService.ts`, `UserValidators.ts`).
    /// More than 25 pronoun changes in 30 minutes (path `pronouns`).
    pub const PRONOUNS_CHANGED_TOO_MANY_TIMES: &str = "PRONOUNS_CHANGED_TOO_MANY_TIMES";
    /// More than 25 bio changes in 30 minutes (path `bio`).
    pub const BIO_CHANGED_TOO_MANY_TIMES: &str = "BIO_CHANGED_TOO_MANY_TIMES";
    /// More than 25 accent colour changes in 30 minutes (path `accent_color`).
    pub const ACCENT_COLOR_CHANGED_TOO_MANY_TIMES: &str = "ACCENT_COLOR_CHANGED_TOO_MANY_TIMES";
    /// More than 5 username changes in 3 hours (path `username`).
    pub const USERNAME_CHANGED_TOO_MANY_TIMES: &str = "USERNAME_CHANGED_TOO_MANY_TIMES";
    /// Someone else has that username (path `username`).
    pub const USERNAME_ALREADY_TAKEN: &str = "USERNAME_ALREADY_TAKEN";
    /// The decoded image is over the account's `avatar_max_size` (path `avatar` or `banner`).
    pub const IMAGE_SIZE_EXCEEDS_LIMIT: &str = "IMAGE_SIZE_EXCEEDS_LIMIT";
    /// Not an image format the server takes, or an animated AVIF.
    pub const INVALID_IMAGE_FORMAT: &str = "INVALID_IMAGE_FORMAT";
    /// An animated avatar without `feature_animated_avatar`; also an animated banner.
    pub const ANIMATED_AVATARS_REQUIRE_PREMIUM: &str = "ANIMATED_AVATARS_REQUIRE_PREMIUM";
    /// Any banner without `feature_animated_banner` (path `banner`).
    pub const BANNERS_REQUIRE_PREMIUM: &str = "BANNERS_REQUIRE_PREMIUM";
    /// More than 25 avatar changes in 30 minutes (path `avatar`).
    pub const AVATAR_CHANGED_TOO_MANY_TIMES: &str = "AVATAR_CHANGED_TOO_MANY_TIMES";
    /// More than 25 banner changes in 30 minutes (path `banner`).
    pub const BANNER_CHANGED_TOO_MANY_TIMES: &str = "BANNER_CHANGED_TOO_MANY_TIMES";
    /// A username that is not 1 to 32 characters.
    pub const USERNAME_LENGTH_INVALID: &str = "USERNAME_LENGTH_INVALID";
    /// A username with characters other than `[a-zA-Z0-9_]`.
    pub const USERNAME_INVALID_CHARACTERS: &str = "USERNAME_INVALID_CHARACTERS";
    /// The username `everyone` or `here`.
    pub const USERNAME_RESERVED_VALUE: &str = "USERNAME_RESERVED_VALUE";
    /// A username containing `fluxer` or `system message`.
    pub const USERNAME_CANNOT_CONTAIN_RESERVED_TERMS: &str =
        "USERNAME_CANNOT_CONTAIN_RESERVED_TERMS";
    /// A display name that is not 1 to 32 characters after sanitising.
    pub const GLOBAL_NAME_LENGTH_INVALID: &str = "GLOBAL_NAME_LENGTH_INVALID";
    /// A bio over the account's `max_bio_length` (path `bio`).
    pub const CONTENT_EXCEEDS_MAX_LENGTH: &str = "CONTENT_EXCEEDS_MAX_LENGTH";

    // User settings (Settings spec §8.5, §9.5).
    /// A wrong authenticator or backup code given to the route itself (path `code`:
    /// `POST /users/@me/mfa/totp/enable` and `…/disable`), not to the identity check.
    pub const INVALID_CODE: &str = "INVALID_CODE";
    /// A second change of the voice activity default within 24 hours (path
    /// `share_voice_activity`). The wait is only in the localised `message`
    /// (`retry_after` is not a member of the body); the client counts it from
    /// `last_voice_activity_sharing_change_at`.
    pub const VOICE_ACTIVITY_SHARING_ON_COOLDOWN: &str = "VOICE_ACTIVITY_SHARING_ON_COOLDOWN";
}
