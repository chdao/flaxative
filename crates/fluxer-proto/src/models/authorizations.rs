//! The applications the user authorized, the Authorized apps page (Settings spec §8.7).
//!
//! Shapes: `fork:packages/schema/src/domains/oauth/OAuthSchemas.ts:313-324`
//! (`OAuth2AuthorizationResponse`) and `OAuth2AuthorizationsBulkRevokeRequest`, checked against
//! the vendored OpenAPI document. Neither route takes the identity check.
//!
//! An application's name is personal data (it says what the user uses): the response types
//! print their name only in `Debug` (Settings spec §13.1).

use std::fmt;

use serde::{Deserialize, Serialize};

use super::null_to_default;
use crate::{Snowflake, Timestamp};

/// `POST /oauth2/@me/authorizations/revoke` takes 1 to 100 ids.
pub const REVOKE_AUTHORIZATIONS_MAX: usize = 100;

/// One entry of `GET /oauth2/@me/authorizations` (`OAuth2AuthorizationResponse`).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OAuth2Authorization {
    pub application: AuthorizedApplication,
    /// The granted scopes (at most 50), shown with the original's descriptions.
    #[serde(default, deserialize_with = "null_to_default")]
    pub scopes: Vec<String>,
    pub authorized_at: Timestamp,
}

impl fmt::Debug for OAuth2Authorization {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("OAuth2Authorization")
    }
}

/// [`OAuth2Authorization::application`].
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthorizedApplication {
    pub id: Snowflake,
    pub name: String,
    /// Icon hash. Always sent; may be `null`.
    #[serde(default)]
    pub icon: Option<String>,
    /// Always sent; may be `null`. (The vendored document lists it as required but leaves it
    /// out of the properties; the schema has it.)
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub bot_public: bool,
}

impl fmt::Debug for AuthorizedApplication {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AuthorizedApplication")
    }
}

/// Body of `POST /oauth2/@me/authorizations/revoke` (`OAuth2AuthorizationsBulkRevokeRequest`):
/// 1 to [`REVOKE_AUTHORIZATIONS_MAX`] application ids. Answered by 204.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RevokeAuthorizationsRequest {
    pub application_ids: Vec<Snowflake>,
}
