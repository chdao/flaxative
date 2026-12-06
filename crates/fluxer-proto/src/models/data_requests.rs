//! Data export ("harvest") and "Delete my messages" (Settings spec §9.3, §9.4).
//!
//! Shapes: `fork:packages/schema/src/domains/user/UserHarvestSchemas.ts`
//! (`HarvestCreationResponseSchema`, `HarvestStatusResponseSchema`,
//! `HarvestDownloadUrlResponse`), `UserRequestSchemas.ts:756-851`
//! (`BulkDeleteSelfMessagesFilter`, `BulkDeleteSelfMessagesRequest`, `HarvestSelfDataRequest`),
//! checked against the vendored OpenAPI document.
//!
//! The export link and the filter of a deletion request print their name only in `Debug`,
//! and the link is a [`SecretString`] (Settings spec §13.1).

use std::fmt;

use secrecy::SecretString;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::SudoVerification;
use super::account::secret_string;
use crate::{Snowflake, Timestamp};

/// Each guild id list of a [`MessageFilter`] holds at most 500 ids.
pub const FILTER_GUILD_IDS_MAX: usize = 500;

/// The state of an export (`HarvestStatus`). A value this client does not know is kept.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum HarvestStatus {
    Pending,
    Processing,
    Completed,
    Failed,
    Unknown(String),
}

impl HarvestStatus {
    /// The wire value.
    #[must_use]
    pub fn as_str(&self) -> &str {
        match self {
            Self::Pending => "pending",
            Self::Processing => "processing",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Unknown(value) => value,
        }
    }

    /// Still running: the page polls `GET /users/@me/harvest/latest` (every 10 s in the
    /// original, `DataExportTab.tsx:24`).
    #[must_use]
    pub fn is_in_progress(&self) -> bool {
        matches!(self, Self::Pending | Self::Processing)
    }
}

impl Serialize for HarvestStatus {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for HarvestStatus {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = String::deserialize(deserializer)?;
        Ok(match value.as_str() {
            "pending" => Self::Pending,
            "processing" => Self::Processing,
            "completed" => Self::Completed,
            "failed" => Self::Failed,
            _ => Self::Unknown(value),
        })
    }
}

/// Answer of `POST /users/@me/harvest` and `POST /users/@me/harvest/filtered`
/// (`HarvestCreationResponseSchema`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HarvestCreated {
    pub harvest_id: Snowflake,
    pub status: HarvestStatus,
    pub created_at: Timestamp,
}

/// Answer of `GET /users/@me/harvest/latest` (`HarvestStatusResponseSchema`; the route answers
/// `null` when there was never an export, so read it as `Option<Harvest>`). Every member but
/// the first three is always sent and may be `null`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Harvest {
    pub harvest_id: Snowflake,
    pub status: HarvestStatus,
    pub created_at: Timestamp,
    #[serde(default)]
    pub started_at: Option<Timestamp>,
    #[serde(default)]
    pub completed_at: Option<Timestamp>,
    #[serde(default)]
    pub failed_at: Option<Timestamp>,
    /// Bytes, as a decimal string.
    #[serde(default)]
    pub file_size: Option<String>,
    /// 0 to 100.
    #[serde(default, serialize_with = "whole_number")]
    pub progress_percent: f64,
    #[serde(default)]
    pub progress_step: Option<String>,
    #[serde(default)]
    pub error_message: Option<String>,
    #[serde(default)]
    pub download_url_expires_at: Option<Timestamp>,
    #[serde(default)]
    pub expires_at: Option<Timestamp>,
}

/// Answer of `GET /users/@me/harvest/{id}/download` (`HarvestDownloadUrlResponse`): a link
/// good for seven days. It is opened in the browser and never stored or logged.
#[derive(Clone, Serialize, Deserialize)]
pub struct HarvestDownload {
    #[serde(with = "secret_string")]
    pub download_url: SecretString,
    pub expires_at: Timestamp,
}

impl fmt::Debug for HarvestDownload {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("HarvestDownload")
    }
}

/// [`MessageFilter::scope`] (`BulkDeleteSelfMessagesScope`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FilterScope {
    /// The kinds and communities the filter names.
    #[default]
    Selected,
    /// Only messages in places the user can no longer reach (deletion only).
    InaccessibleOnly,
}

/// [`MessageFilter::guild_filter_mode`] (`BulkDeleteSelfMessagesGuildFilterMode`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GuildFilterMode {
    /// Every community but `excluded_guild_ids`.
    #[default]
    Exclude,
    /// Only `included_guild_ids`.
    IncludeOnly,
}

/// Which of the user's messages a deletion or a filtered export covers
/// (`BulkDeleteSelfMessagesFilter`). Always written whole, as the original's `buildFilter`
/// sends it (`DataRequestModal.tsx:504-518`): unused id lists are `[]`, unset dates `null`.
/// The body of `POST /users/@me/harvest/filtered` is this alone.
#[expect(
    clippy::struct_excessive_bools,
    reason = "the wire object has four independent switches"
)]
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageFilter {
    #[serde(default)]
    pub scope: FilterScope,
    #[serde(default = "yes")]
    pub include_dms: bool,
    #[serde(default = "yes")]
    pub include_dms_closed: bool,
    #[serde(default = "yes")]
    pub include_group_dms: bool,
    #[serde(default = "yes")]
    pub include_guilds: bool,
    #[serde(default)]
    pub guild_filter_mode: GuildFilterMode,
    /// At most [`FILTER_GUILD_IDS_MAX`].
    #[serde(default)]
    pub excluded_guild_ids: Vec<Snowflake>,
    /// At most [`FILTER_GUILD_IDS_MAX`].
    #[serde(default)]
    pub included_guild_ids: Vec<Snowflake>,
    /// Inclusive.
    #[serde(default)]
    pub start_date: Option<Timestamp>,
    /// Exclusive.
    #[serde(default)]
    pub end_date: Option<Timestamp>,
}

/// The server's defaults: every kind, every community, all time.
impl Default for MessageFilter {
    fn default() -> Self {
        Self {
            scope: FilterScope::Selected,
            include_dms: true,
            include_dms_closed: true,
            include_group_dms: true,
            include_guilds: true,
            guild_filter_mode: GuildFilterMode::Exclude,
            excluded_guild_ids: Vec::new(),
            included_guild_ids: Vec::new(),
            start_date: None,
            end_date: None,
        }
    }
}

impl fmt::Debug for MessageFilter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("MessageFilter")
    }
}

/// Body of `POST /users/@me/messages/bulk-delete-mine` (`BulkDeleteSelfMessagesRequest`): the
/// filter with the identity check's answer. Answered by 202; the result arrives later as a
/// system message.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BulkDeleteMyMessagesRequest {
    #[serde(flatten)]
    pub filter: MessageFilter,
    #[serde(flatten)]
    pub sudo: SudoVerification,
}

impl fmt::Debug for BulkDeleteMyMessagesRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("BulkDeleteMyMessagesRequest")
    }
}

fn yes() -> bool {
    true
}

/// Writes a whole number as an integer (`42`, not `42.0`), as the server sends it.
#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde calls serialize_with with a reference"
)]
fn whole_number<S: Serializer>(value: &f64, serializer: S) -> Result<S::Ok, S::Error> {
    super::seconds::serialize(&Some(*value), serializer)
}
