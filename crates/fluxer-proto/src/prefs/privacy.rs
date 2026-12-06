//! `SyncedPreferences.privacy` (top-level field 80): the `PrivacyPreferences` message of
//! `packages/schema/proto/fluxer/user/preferences/v1/preferences.proto` (upstream sync at
//! 45cc79a94). Same treatment as the accessibility block: the owned members are rewritten in
//! place, every other member copied byte for byte. `encode(decode(x)) == x`.
//!
//! | # | member | proto type | wire type |
//! |---|---|---|---|
//! | 1 | `disable_stream_previews` | `bool` | `VARINT` |
//! | 2 | `show_active_now` | `optional bool` | `VARINT` |
//! | 3 | `preupload_message_attachments` | `optional bool` | `VARINT` |
//!
//! The original (`fluxer_app/src/features/user/state/PrivacyPreferences.ts:33-89`) leaves an
//! `optional` member out when it equals its default; the setters here do the same.

use super::PrefsError;
use super::accessibility::{implicit_bool, optional_bool, splice};
use super::wire::{self, WireValue};

/// The members owned, in field-number order.
const OWNED: [u32; 3] = [1, 2, 3];

/// `SHOW_ACTIVE_NOW_DEFAULT` (`PrivacyPreferences.ts:10`).
const SHOW_ACTIVE_NOW_DEFAULT: bool = true;

/// `PREUPLOAD_MESSAGE_ATTACHMENTS_DEFAULT_ON_AFTER`, 2026-06-04T16:10:00.000Z, in Unix
/// milliseconds (`PrivacyPreferences.ts:11-12`).
const PREUPLOAD_DEFAULT_ON_AFTER_MS: i64 = 1_780_589_400_000;

/// `SyncedPreferences.privacy`: the three members, as on the wire, plus the block's bytes.
///
/// `Default` is the absent block.
#[derive(Clone, Debug, Default)]
pub struct PrivacyPrefs {
    /// `disable_stream_previews = 1`: do not send previews of one's own stream.
    pub disable_stream_previews: bool,
    /// `show_active_now = 2`: `None` is the default (shown). Prefer
    /// [`set_show_active_now`](Self::set_show_active_now), which writes as the original does.
    pub show_active_now: Option<bool>,
    /// `preupload_message_attachments = 3`: `None` is the account's default (see
    /// [`preupload_default_for_account_created_at`](Self::preupload_default_for_account_created_at)).
    pub preupload_message_attachments: Option<bool>,
    /// The block as decoded (every occurrence of field 80, concatenated).
    raw: Vec<u8>,
    /// The encoding of each [`OWNED`] member as decoded.
    decoded: [Vec<u8>; 3],
}

/// Equal when the owned members are; the members this client does not own are not
/// compared (the snapshot's own equality compares its bytes).
impl PartialEq for PrivacyPrefs {
    fn eq(&self, other: &Self) -> bool {
        self.encodings() == other.encodings()
    }
}

impl Eq for PrivacyPrefs {}

impl PrivacyPrefs {
    /// Reads the block from the payload of every occurrence of top-level field 80,
    /// concatenated.
    pub(crate) fn from_bytes(raw: Vec<u8>) -> Result<Self, PrefsError> {
        let mut prefs = Self::default();
        for field in wire::fields(&raw)? {
            match (field.number, field.value) {
                (1, WireValue::Varint(v)) => prefs.disable_stream_previews = v != 0,
                (2, WireValue::Varint(v)) => prefs.show_active_now = Some(v != 0),
                (3, WireValue::Varint(v)) => prefs.preupload_message_attachments = Some(v != 0),
                _ => {}
            }
        }
        prefs.decoded = prefs.encodings();
        prefs.raw = raw;
        Ok(prefs)
    }

    /// "Show active now on the home screen", default on.
    #[must_use]
    pub fn show_active_now_value(&self) -> bool {
        self.show_active_now.unwrap_or(SHOW_ACTIVE_NOW_DEFAULT)
    }

    /// Sets "Show active now", leaving the member out when it is the default
    /// (`PrivacyPreferences.ts:50`).
    pub fn set_show_active_now(&mut self, value: bool) {
        self.show_active_now = (value != SHOW_ACTIVE_NOW_DEFAULT).then_some(value);
    }

    /// Whether attachments upload while the message is being written; `default_on` is
    /// [`preupload_default_for_account_created_at`](Self::preupload_default_for_account_created_at)
    /// for the signed-in account.
    #[must_use]
    pub fn preupload_message_attachments_value(&self, default_on: bool) -> bool {
        self.preupload_message_attachments.unwrap_or(default_on)
    }

    /// Sets the early upload, leaving the member out when it equals the account's default
    /// (`PrivacyPreferences.ts:51-54,86-89`).
    pub fn set_preupload_message_attachments(&mut self, value: bool, default_on: bool) {
        self.preupload_message_attachments = (value != default_on).then_some(value);
    }

    /// The original's default for the early upload: on for accounts created from
    /// 2026-06-04T16:10:00Z on (the account's snowflake time, Unix milliseconds).
    #[must_use]
    pub const fn preupload_default_for_account_created_at(created_at_ms: i64) -> bool {
        created_at_ms >= PREUPLOAD_DEFAULT_ON_AFTER_MS
    }

    /// The block's bytes (the payload of top-level field 80), unchanged members copied in
    /// place.
    #[must_use]
    pub(crate) fn to_bytes(&self) -> Vec<u8> {
        splice(&self.raw, &OWNED, &self.decoded, &self.encodings())
    }

    fn encodings(&self) -> [Vec<u8>; 3] {
        [
            implicit_bool(1, self.disable_stream_previews),
            optional_bool(2, self.show_active_now),
            optional_bool(3, self.preupload_message_attachments),
        ]
    }
}
