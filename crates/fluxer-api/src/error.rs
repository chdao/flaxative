//! [`ApiError`] and the mapping from a failed HTTP response to it.

use std::time::Duration;

use reqwest::StatusCode;
use reqwest::header::HeaderMap;
use serde_json::Value;

use crate::account::ACCOUNT_VALIDATION_CODES;
use crate::captcha::{AltchaChallenge, CODE_CAPTCHA_REQUIRED, CODE_INVALID_CAPTCHA};
use crate::guild_tags::GUILD_TAG_VALIDATION_CODES;
use crate::moderation::MODERATION_VALIDATION_CODES;
use crate::ratelimit;
use crate::voice::ENTRANCE_SOUND_VALIDATION_CODES;

/// Result of every endpoint in this crate.
pub type Result<T, E = ApiError> = std::result::Result<T, E>;
/// `code` of the fork's `IpAuthorizationRequiredError`.
const CODE_IP_AUTHORIZATION_REQUIRED: &str = "IP_AUTHORIZATION_REQUIRED";
/// `code` of the fork's `InputValidationError`.
const CODE_INVALID_FORM_BODY: &str = "INVALID_FORM_BODY";
/// `PASSWORD_NOT_SET` (`ValidationErrorCodes.ts`): the identity check was answered with a
/// password by an account that has none.
const CODE_PASSWORD_NOT_SET: &str = "PASSWORD_NOT_SET";

/// The codes a wrong answer to the identity check comes back with
/// (`api/auth/services/SudoVerificationService.ts:95,109,116`), once
/// [`ApiError::classify`] has lifted them out of the `INVALID_FORM_BODY` that carries them.
pub const SUDO_VERIFICATION_CODES: [&str; 3] = [
    fluxer_proto::errors::validation::INVALID_PASSWORD,
    fluxer_proto::errors::validation::INVALID_MFA_CODE,
    CODE_PASSWORD_NOT_SET,
];

/// Why a request failed.
#[derive(Debug, thiserror::Error)]
pub enum ApiError {
    /// 401: there is no token, or the server no longer accepts it. The core turns this into
    /// a re-login.
    #[error("the instance did not accept the session (401)")]
    Unauthorized,
    /// The instance wants a solved captcha with this request (error code `CAPTCHA_REQUIRED`
    /// or `INVALID_CAPTCHA`) and the client could not provide one: the challenge is not an
    /// ALTCHA v2 proof of work this client can solve, solving it took longer than
    /// [`SOLVE_TIMEOUT`](crate::captcha::SOLVE_TIMEOUT), or the server still refused after
    /// [`MAX_SOLVES`](crate::captcha::MAX_SOLVES) solutions. `site_key` is the `site_key` field of the error body
    /// when there is one; the fork's ALTCHA challenge has none.
    #[error("the instance requires a captcha for this request, and it could not be solved")]
    CaptchaRequired { site_key: Option<String> },
    /// Login from an address the account has not used before: the server e-mailed a
    /// confirmation link (error code `IP_AUTHORIZATION_REQUIRED`).
    #[error("this IP address has to be authorized first; the instance sent a confirmation e-mail")]
    IpAuthorizationRequired,
    /// 429 that was not retried, or was retried once and hit again.
    #[error("rate limited; retry after {retry_after:?}")]
    RateLimited { retry_after: Duration },
    /// Any other non-success status. `code` and `message` come from the API's JSON error
    /// body; when the body is something else (a proxy's error page), `code` is `None` and
    /// `message` is the status text. A 400 `INVALID_FORM_BODY` whose `errors[]` holds an
    /// entrance-sound code (`ENTRANCE_SOUND_QUOTA_REACHED`, ...), a moderation code
    /// (`USER_IS_NOT_BANNED`, `TIMEOUT_CANNOT_EXCEED_365_DAYS`) or an account code
    /// (`INVALID_CODE`, `VOICE_ACTIVITY_SHARING_ON_COOLDOWN`) or a community tag badge code
    /// (`CUSTOM_EMOJI_NOT_FOUND`, `NOT_A_VALID_UNICODE_EMOJI`) carries that code and that
    /// entry's message instead; any other `INVALID_FORM_BODY` with `errors[]` carries their
    /// distinct messages joined by a space (the original's `extractErrorMessage`).
    #[error("HTTP {status}: {message}")]
    Http {
        status: u16,
        code: Option<String>,
        message: String,
    },
    /// 400 `INVALID_FORM_BODY` whose `errors[]` name the request's fields, for the requests
    /// whose form shows them under the fields (only `ApiClient::update_guild`, #749, and
    /// `ApiClient::update_profile`, #1560; every other
    /// request sees such a refusal as [`ApiError::Http`]). `message` is what [`ApiError::Http`]
    /// would carry (the fields' messages joined); `fields` the entries, in the server's order.
    /// Never a refusal of the identity check's fields.
    #[error("HTTP 400: {message}")]
    Invalid {
        message: String,
        fields: Vec<fluxer_proto::errors::ApiFieldError>,
    },
    /// 503 whose answer named a wait in its `Retry-After` header: the server is busy with this
    /// request for a while (a personal name banner slot still being deleted, a full encode
    /// queue: `SERVICE_UNAVAILABLE`). `code` and `message` as [`ApiError::Http`]. A 503 without
    /// a usable `Retry-After` is an [`ApiError::Http`], as before.
    #[error("HTTP 503: {message}; retry after {retry_after:?}")]
    Unavailable {
        retry_after: Duration,
        code: Option<String>,
        message: String,
    },
    /// The request did not complete: DNS, connect, TLS, timeout, or a request that could
    /// not be built.
    #[error("transport error: {0}")]
    Transport(#[from] reqwest::Error),
    /// A success response whose body is not the expected JSON.
    #[error("could not decode the response body: {0}")]
    Decode(#[from] serde_json::Error),
}

impl ApiError {
    /// The API's error code of an [`ApiError::Http`] (one of `fluxer_proto::errors`, or a
    /// nested validation code this crate lifts out); `None` for every other kind.
    #[must_use]
    pub fn code(&self) -> Option<&str> {
        match self {
            Self::Http { code, .. } | Self::Unavailable { code, .. } => code.as_deref(),
            _ => None,
        }
    }

    /// How long the server asked to wait: a 429's ([`ApiError::RateLimited`]) or a busy
    /// 503's ([`ApiError::Unavailable`]); `None` for every other kind.
    #[must_use]
    pub fn retry_after(&self) -> Option<Duration> {
        match self {
            Self::RateLimited { retry_after } | Self::Unavailable { retry_after, .. } => {
                Some(*retry_after)
            }
            _ => None,
        }
    }

    /// The server asks for the identity check before it does this: a 403
    /// `SUDO_MODE_REQUIRED` (`RestTransport.ts` `isSudoRequiredFailure`). The same request,
    /// with the answer in its body, is what to send next.
    #[must_use]
    pub fn is_sudo_required(&self) -> bool {
        matches!(
            self,
            Self::Http { status: 403, code: Some(code), .. } if code == fluxer_proto::errors::SUDO_MODE_REQUIRED
        )
    }

    /// The answer given to the identity check was wrong: a 400 `INVALID_FORM_BODY` naming one
    /// of its fields (`RestTransport.ts` `isSudoVerificationFailure`), which arrives as that
    /// field's code (one of [`SUDO_VERIFICATION_CODES`]) and message. On the sudo-capable
    /// routes the refusal's field paths decide, whatever the entry's code (or none, #724):
    /// [`ApiError::with_sudo_fields`] gives such a refusal its field's verification code.
    #[must_use]
    pub fn is_sudo_verification_failure(&self) -> bool {
        matches!(
            self,
            Self::Http { status: 400, code: Some(code), .. }
                if SUDO_VERIFICATION_CODES.contains(&code.as_str())
        )
    }

    /// `self` with the identity check's verification code when it is a 400
    /// `INVALID_FORM_BODY` whose `fields` (the refusal's `errors[]`) name one of the identity
    /// check's fields (`SUDO_VERIFICATION_FIELDS`) and its code is not already one of
    /// [`SUDO_VERIFICATION_CODES`]: an entry without a code, or with a schema code (a length,
    /// a type), on `password`, `mfa_code` or `mfa_method` is a refused answer all the same, as
    /// the original decides by path (`isSudoVerificationFailure`, #724). The code becomes
    /// `INVALID_PASSWORD` for `password` and `INVALID_MFA_CODE` for the other fields; the
    /// message is that entry's when it has one. Only the sudo-capable routes apply this (the
    /// original asks again only for a request that carried an answer); else `self`.
    #[must_use]
    pub(crate) fn with_sudo_fields(self, fields: &[fluxer_proto::errors::ApiFieldError]) -> Self {
        let Self::Http {
            status: 400,
            code,
            message,
        } = self
        else {
            return self;
        };
        if code
            .as_deref()
            .is_some_and(|code| SUDO_VERIFICATION_CODES.contains(&code))
        {
            return Self::Http {
                status: 400,
                code,
                message,
            };
        }
        let Some(field) = fields.iter().find(|field| {
            fluxer_proto::errors::SUDO_VERIFICATION_FIELDS.contains(&field.path.as_str())
        }) else {
            return Self::Http {
                status: 400,
                code,
                message,
            };
        };
        let verification = if field.path == "password" {
            fluxer_proto::errors::validation::INVALID_PASSWORD
        } else {
            fluxer_proto::errors::validation::INVALID_MFA_CODE
        };
        let message = if field.message.trim().is_empty() {
            message
        } else {
            field.message.clone()
        };
        Self::Http {
            status: 400,
            code: Some(verification.to_owned()),
            message,
        }
    }

    /// `self` as [`ApiError::Invalid`] when it is a 400 `INVALID_FORM_BODY` and `fields` (the
    /// refusal's `errors[]`) name none of the identity check's fields; else `self`.
    #[must_use]
    pub(crate) fn with_fields(self, fields: Vec<fluxer_proto::errors::ApiFieldError>) -> Self {
        let sudo = fields.iter().any(|field| {
            fluxer_proto::errors::SUDO_VERIFICATION_FIELDS.contains(&field.path.as_str())
        });
        match self {
            Self::Http {
                status: 400,
                code: Some(code),
                message,
            } if code == CODE_INVALID_FORM_BODY && !fields.is_empty() && !sudo => {
                Self::Invalid { message, fields }
            }
            other => other,
        }
    }

    /// The instance has no such route: 404 or 405. A caller that tried a newer endpoint (for
    /// example `POST /read-states/ack`) then sends the older one, as the original does
    /// (`ReadStates.ts:997`). Like the original, only the status is looked at, not the code.
    #[must_use]
    pub fn is_missing_endpoint(&self) -> bool {
        matches!(
            self,
            Self::Http {
                status: 404 | 405,
                ..
            }
        )
    }

    /// Classifies a non-success response. The body is whatever the server sent; it is only
    /// read as the API's `{code, message, ...}` object when it parses as one.
    pub(crate) fn from_response(status: StatusCode, headers: &HeaderMap, body: &[u8]) -> Self {
        Self::classify(status, headers, body).0
    }

    /// [`ApiError::from_response`], plus the ALTCHA challenge of a 400 captcha error when the
    /// body holds one the client can solve (the web app only reads challenges from 400s).
    pub(crate) fn classify(
        status: StatusCode,
        headers: &HeaderMap,
        body: &[u8],
    ) -> (Self, Option<AltchaChallenge>) {
        let body: Option<Value> = serde_json::from_slice(body).ok();
        let field = |name: &str| {
            body.as_ref()
                .and_then(|b| b.get(name))
                .and_then(Value::as_str)
                .map(str::to_owned)
        };

        if status == StatusCode::TOO_MANY_REQUESTS {
            let error = Self::RateLimited {
                retry_after: ratelimit::retry_after(headers, body.as_ref()),
            };
            return (error, None);
        }
        let mut code = field("code");
        let mut message = field("message");
        // The entrance-sound service's refusals and the moderation codes a caller maps
        // (`USER_IS_NOT_BANNED`, `TIMEOUT_CANNOT_EXCEED_365_DAYS`) are nested validation errors;
        // their own code is the one a caller acts on.
        if status == StatusCode::BAD_REQUEST
            && code.as_deref() == Some(CODE_INVALID_FORM_BODY)
            && let Some(entry) = body
                .as_ref()
                .and_then(|b| b.get("errors"))
                .and_then(Value::as_array)
                .and_then(|errors| {
                    errors.iter().find(|entry| {
                        entry
                            .get("code")
                            .and_then(Value::as_str)
                            .is_some_and(|code| {
                                ENTRANCE_SOUND_VALIDATION_CODES.contains(&code)
                                    || MODERATION_VALIDATION_CODES.contains(&code)
                                    || ACCOUNT_VALIDATION_CODES.contains(&code)
                                    || GUILD_TAG_VALIDATION_CODES.contains(&code)
                            })
                    })
                })
        {
            code = entry.get("code").and_then(Value::as_str).map(str::to_owned);
            if let Some(text) = entry.get("message").and_then(Value::as_str) {
                message = Some(text.to_owned());
            }
        }
        // A wrong answer to the identity check names one of its fields; that field's code and
        // message are what the check shows under the field (`isSudoVerificationFailure`).
        if status == StatusCode::BAD_REQUEST
            && code.as_deref() == Some(CODE_INVALID_FORM_BODY)
            && let Some((entry_code, entry_message)) = sudo_field_error(body.as_ref())
        {
            code = Some(entry_code);
            if let Some(text) = entry_message {
                message = Some(text);
            }
        }
        // Any other validation refusal reads as its fields' messages, as the original shows
        // it (`extractErrorMessage`, `lib/forms`): each distinct message once, joined by a
        // space; the top-level "Input Validation Error" only when there are none.
        if status == StatusCode::BAD_REQUEST
            && code.as_deref() == Some(CODE_INVALID_FORM_BODY)
            && let Some(text) = field_messages(body.as_ref())
        {
            message = Some(text);
        }
        match code.as_deref() {
            Some(CODE_CAPTCHA_REQUIRED | CODE_INVALID_CAPTCHA) => {
                let challenge = match (status, &body) {
                    (StatusCode::BAD_REQUEST, Some(body)) => AltchaChallenge::from_error_body(body)
                        .inspect_err(|error| tracing::warn!(%error, "cannot solve this captcha"))
                        .ok(),
                    _ => None,
                };
                let error = Self::CaptchaRequired {
                    site_key: field("site_key"),
                };
                return (error, challenge);
            }
            Some(CODE_IP_AUTHORIZATION_REQUIRED) => return (Self::IpAuthorizationRequired, None),
            _ => {}
        }
        if status == StatusCode::UNAUTHORIZED {
            return (Self::Unauthorized, None);
        }
        let message = message.unwrap_or_else(|| {
            status
                .canonical_reason()
                .unwrap_or("unexpected status")
                .to_owned()
        });
        if status == StatusCode::SERVICE_UNAVAILABLE
            && let Some(retry_after) = ratelimit::retry_after_header(headers)
        {
            let error = Self::Unavailable {
                retry_after,
                code,
                message,
            };
            return (error, None);
        }
        let error = Self::Http {
            status: status.as_u16(),
            code,
            message,
        };
        (error, None)
    }
}

/// The code and message of the first `errors[]` entry whose path is one of the identity
/// check's fields (`SUDO_VERIFICATION_FIELDS`), when it has a code.
fn sudo_field_error(body: Option<&Value>) -> Option<(String, Option<String>)> {
    body?.get("errors")?.as_array()?.iter().find_map(|entry| {
        let path = entry
            .get("path")
            .or_else(|| entry.get("field"))
            .and_then(Value::as_str)?;
        if !fluxer_proto::errors::SUDO_VERIFICATION_FIELDS.contains(&path) {
            return None;
        }
        let code = entry.get("code").and_then(Value::as_str)?;
        let message = entry
            .get("message")
            .and_then(Value::as_str)
            .filter(|text| !text.trim().is_empty())
            .map(str::to_owned);
        Some((code.to_owned(), message))
    })
}

/// The distinct `errors[].message`s of a validation refusal, in order, joined by a space;
/// `None` when there are none.
fn field_messages(body: Option<&Value>) -> Option<String> {
    let mut messages: Vec<&str> = Vec::new();
    for entry in body?.get("errors")?.as_array()? {
        if let Some(text) = entry.get("message").and_then(Value::as_str)
            && !text.trim().is_empty()
            && !messages.contains(&text)
        {
            messages.push(text);
        }
    }
    (!messages.is_empty()).then(|| messages.join(" "))
}
