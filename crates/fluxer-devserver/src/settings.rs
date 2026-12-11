//! The account's settings (Settings plan, Task 6; spec §5.1–§5.3, §9.1, §9.5), answered as the
//! fork's API does:
//!
//! - `PATCH /users/@me/settings` (`api/user/services/UserAccountSettingsService.ts:91-330`):
//!   the members sent replace the stored ones and the full settings go out as
//!   `USER_SETTINGS_UPDATE` (`chat.rs` stores them). `incoming_call_flags` and
//!   `group_dm_add_permission_flags` are normalised first (`:431-455`). A
//!   `synced_preferences` write with a `synced_preferences_base_hash` that is not the
//!   lowercase hex SHA-256 of the stored snapshot's bytes is 409 `SYNCED_PREFERENCES_CONFLICT`
//!   and changes nothing (`:295-303`, `hashSyncedPreferencesSnapshot`); without a hash it is
//!   unconditional. A snapshot that is not base64 protobuf is 400 `INVALID_FORMAT` on
//!   `synced_preferences`, one over 512 KiB `TOO_LARGE`; the empty one is stored as `null`.
//!   `locale` and `regional_format` are stored and echoed like every member; a
//!   `regional_format` that is neither `null` nor of the server's pattern is 400
//!   `INVALID_FORMAT` on `regional_format` and changes nothing
//!   (`packages/schema/src/primitives/LocaleSchema.ts:61-63`, i18n Task 5).
//! - `PUT /users/@me/settings/voice-activity-sharing` (`:468-585`): one change per 24 hours,
//!   counted from the user's `last_voice_activity_sharing_change_at`, which the change sets
//!   (`USER_UPDATE`); otherwise 400 `INVALID_FORM_BODY` with `share_voice_activity`
//!   `VOICE_ACTIVITY_SHARING_ON_COOLDOWN` and, as on the fork, no `retry_after` member. A
//!   changed default goes out as `USER_SETTINGS_UPDATE`. The answer is the private user.
//! - `[settings]` of a scenario: the scenario's clock, which every route of this sub-project
//!   reads instead of the system's (TOTP codes, the cooldown, the dates written), and the
//!   steps fired by name (`DevServer::settings_script`): another device's settings write, an
//!   export moving on, a refusal of the next settings write.
//!
//! Differences, deliberate: the snapshot is stored as sent, not re-encoded canonically (the
//! hash is of the bytes either way); the age and staff rules of the other members, the custom
//! status checks and the friend `RELATIONSHIP_UPDATE`s of a voice-activity change are not
//! served.

use std::fmt;
use std::time::Duration;

use fluxer_proto::prefs::SyncedPreferences;
use fluxer_proto::{RegionalFormat, Timestamp};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use crate::chat::Refused;
use crate::scenario::World;

/// `SYNCED_PREFERENCES_MAX_BYTES` (`SyncedPreferencesCodec.ts:14-15`): 512 KiB decoded.
const SYNCED_PREFERENCES_MAX_BYTES: usize = 512 * 1024;
/// `VOICE_ACTIVITY_SHARING_COOLDOWN_MS` (`UserConstants.ts:373`).
const VOICE_ACTIVITY_COOLDOWN_MS: u64 = 24 * 60 * 60 * 1000;
/// The scenario's time when `[settings] now` is not given.
const DEFAULT_NOW: &str = "2026-11-22T12:00:00.000Z";

/// `IncomingCallFlags` / `GroupDmAddPermissionFlags` (`UserConstants.ts:318-340`).
const EVERYONE: u64 = 1 << 2;
const FRIENDS_ONLY: u64 = 1 << 3;
const NOBODY: u64 = 1 << 4;
const SILENT_EVERYONE: u64 = 1 << 5;

/// `[settings]` of a scenario.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SettingsConfig {
    /// The scenario's time when the server starts (RFC 3339).
    #[serde(default = "default_now")]
    pub(crate) now: String,
    /// The account has a recovery kit (created at `now`).
    #[serde(default)]
    pub(crate) recovery_kit: bool,
    /// `GET /auth/sessions`: a file under `fixtures/`; the entry with `current` is this
    /// session.
    #[serde(default = "default_sessions")]
    pub(crate) sessions: String,
    /// `GET /users/@me/mfa/webauthn/credentials`: a file under `fixtures/`.
    #[serde(default = "default_passkeys")]
    pub(crate) passkeys: String,
    /// `GET /oauth2/@me/authorizations`: a file under `fixtures/`.
    #[serde(default = "default_authorizations")]
    pub(crate) authorizations: String,
    /// Steps fired by name.
    #[serde(default, rename = "step")]
    pub(crate) steps: Vec<SettingsStep>,
}

impl Default for SettingsConfig {
    fn default() -> Self {
        Self {
            now: default_now(),
            recovery_kit: false,
            sessions: default_sessions(),
            passkeys: default_passkeys(),
            authorizations: default_authorizations(),
            steps: Vec::new(),
        }
    }
}

fn default_now() -> String {
    DEFAULT_NOW.to_owned()
}

fn default_sessions() -> String {
    "rest/account/sessions.json".to_owned()
}

fn default_passkeys() -> String {
    "rest/account/passkeys.json".to_owned()
}

fn default_authorizations() -> String {
    "rest/account/authorizations.json".to_owned()
}

/// `[[settings.step]]`: one of `set`, `harvest`, `refuse_next_write`, `advance_ms` (any
/// combination, applied in that order).
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SettingsStep {
    pub(crate) name: String,
    /// Members another device writes (`USER_SETTINGS_UPDATE`).
    #[serde(default)]
    pub(crate) set: Option<Map<String, Value>>,
    /// The newest export moves to `processing`, `completed` or `failed`.
    #[serde(default)]
    pub(crate) harvest: Option<String>,
    /// The next settings write is refused with this message.
    #[serde(default)]
    pub(crate) refuse_next_write: Option<String>,
    /// The scenario's clock moves on.
    #[serde(default)]
    pub(crate) advance_ms: Option<u64>,
}

impl SettingsConfig {
    /// The start time, or why the scenario is wrong.
    pub(crate) fn check(&self) -> Result<u64, String> {
        for step in &self.steps {
            if let Some(state) = &step.harvest
                && !matches!(state.as_str(), "processing" | "completed" | "failed")
            {
                return Err(format!(
                    "settings step {:?}: harvest must be processing, completed or failed",
                    step.name
                ));
            }
        }
        self.now
            .parse::<Timestamp>()
            .ok()
            .and_then(|now| u64::try_from(now.unix_millis()).ok())
            .ok_or_else(|| format!("[settings] now {:?} is not an RFC 3339 time", self.now))
    }
}

/// Why a settings step could not be played.
#[derive(Debug, thiserror::Error)]
pub enum SettingsScriptError {
    /// The scenario has no `[[settings.step]]` of that name.
    #[error("the scenario has no settings step called {0:?}")]
    UnknownStep(String),
}

/// What the settings routes keep while the server runs.
#[derive(Default)]
pub(crate) struct SettingsState {
    /// The scenario's clock, in Unix milliseconds.
    pub(crate) clock_ms: u64,
    /// The message the next settings write is refused with.
    refuse_next: Option<String>,
}

impl fmt::Debug for SettingsState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SettingsState")
            .field("clock_ms", &self.clock_ms)
            .field("refuse_next", &self.refuse_next.is_some())
            .finish()
    }
}

impl SettingsState {
    pub(crate) fn new(clock_ms: u64) -> Self {
        Self {
            clock_ms,
            refuse_next: None,
        }
    }

    /// The scenario's time as the API writes it.
    pub(crate) fn now(&self) -> Value {
        timestamp(self.clock_ms)
    }
}

/// A Unix millisecond time as the API writes it (`null` when out of range).
pub(crate) fn timestamp(ms: u64) -> Value {
    i64::try_from(ms)
        .ok()
        .and_then(Timestamp::from_unix_millis)
        .map_or(Value::Null, |at| json!(at.to_string()))
}

/// Milliseconds of an API time.
pub(crate) fn millis(value: &Value) -> Option<u64> {
    let at: Timestamp = value.as_str()?.parse().ok()?;
    u64::try_from(at.unix_millis()).ok()
}

/// `hashSyncedPreferencesSnapshot`: lowercase hex SHA-256 of the stored snapshot's bytes
/// (zero bytes when there is none or it cannot be read).
fn snapshot_hash(stored: &Value) -> String {
    let bytes = stored
        .as_str()
        .and_then(|encoded| SyncedPreferences::decode(encoded).ok())
        .map(|prefs| prefs.to_bytes())
        .unwrap_or_default();
    Sha256::digest(&bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// `normalizeIncomingCallFlags`.
fn normalise_incoming_calls(flags: u64) -> u64 {
    let modifiers = flags & SILENT_EVERYONE;
    let mut normalised = flags;
    if normalised & FRIENDS_ONLY == FRIENDS_ONLY {
        normalised = FRIENDS_ONLY | modifiers;
    }
    if normalised & NOBODY == NOBODY {
        normalised = NOBODY | modifiers;
    }
    normalised
}

/// `normalizeGroupDmAddPermissionFlags`.
fn normalise_group_adds(flags: u64) -> u64 {
    let mut normalised = flags;
    if normalised & FRIENDS_ONLY == FRIENDS_ONLY {
        normalised = FRIENDS_ONLY;
    }
    if normalised & NOBODY == NOBODY {
        normalised = NOBODY;
    }
    if normalised & EVERYONE == EVERYONE {
        normalised = EVERYONE;
    }
    normalised
}

impl World {
    /// `PATCH /users/@me/settings`: the scenario's refusal, the conflict check and the
    /// normalisation, then the write itself ([`World::patch_settings`]).
    pub(crate) fn write_settings(&self, body: &Value) -> Result<Value, Refused> {
        let Some(changes) = body.as_object() else {
            return Err(Refused::form("settings", "INVALID_MESSAGE_DATA"));
        };
        let mut changes = changes.clone();
        if let Some(format) = changes.get("regional_format")
            && !format.is_null()
            && format
                .as_str()
                .and_then(RegionalFormat::from_wire)
                .is_none()
        {
            return Err(Refused::form("regional_format", "INVALID_FORMAT"));
        }
        {
            let mut mutable = self.lock();
            if let Some(message) = mutable.settings.refuse_next.take() {
                return Err(Refused::new(400, "INVALID_FORM_BODY", &message));
            }
            if let Some(prefs) = changes.get("synced_preferences").cloned() {
                if let Some(hash) = changes.get("synced_preferences_base_hash")
                    && !hash.is_null()
                    && hash.as_str()
                        != Some(
                            snapshot_hash(&mutable.chat.settings["synced_preferences"]).as_str(),
                        )
                {
                    return Err(Refused::new(
                        409,
                        "SYNCED_PREFERENCES_CONFLICT",
                        "Your preferences changed on another device. Try again.",
                    ));
                }
                changes.insert("synced_preferences".to_owned(), normalise_snapshot(&prefs)?);
            }
        }
        if let Some(flags) = changes.get("incoming_call_flags").and_then(Value::as_u64) {
            changes.insert(
                "incoming_call_flags".to_owned(),
                json!(normalise_incoming_calls(flags)),
            );
        }
        if let Some(flags) = changes
            .get("group_dm_add_permission_flags")
            .and_then(Value::as_u64)
        {
            changes.insert(
                "group_dm_add_permission_flags".to_owned(),
                json!(normalise_group_adds(flags)),
            );
        }
        self.patch_settings(&Value::Object(changes))
    }

    /// `PUT /users/@me/settings/voice-activity-sharing`: the private user.
    pub(crate) fn set_voice_activity_sharing(&self, body: &Value) -> Result<Value, Refused> {
        let Some(share) = body["share_voice_activity"].as_bool() else {
            return Err(Refused::form("share_voice_activity", "INVALID_FORMAT"));
        };
        let mut mutable = self.lock();
        let now = mutable.settings.clock_ms;
        let user = self.user_now(&mutable);
        if let Some(last) = millis(&user["last_voice_activity_sharing_change_at"]) {
            let elapsed = now.saturating_sub(last);
            if elapsed < VOICE_ACTIVITY_COOLDOWN_MS {
                let seconds = (VOICE_ACTIVITY_COOLDOWN_MS - elapsed).div_ceil(1000);
                return Err(Refused::form_message(
                    "share_voice_activity",
                    "VOICE_ACTIVITY_SHARING_ON_COOLDOWN",
                    &format!(
                        "You can only update your voice activity sharing default once every 24 \
                         hours. Please try again in {seconds} seconds."
                    ),
                ));
            }
        }
        let changed = mutable.chat.settings["default_share_voice_activity"]
            .as_bool()
            .unwrap_or(true)
            != share;
        if !mutable.chat.settings.is_object() {
            mutable.chat.settings = json!({});
        }
        mutable.chat.settings["default_share_voice_activity"] = json!(share);
        let settings = mutable.chat.settings.clone();
        let at = mutable.settings.now();
        mutable
            .account
            .set_user("last_voice_activity_sharing_change_at", at);
        let user = self.user_now(&mutable);
        drop(mutable);
        self.dispatch("USER_UPDATE", user.clone());
        if changed {
            self.dispatch("USER_SETTINGS_UPDATE", settings);
        }
        Ok(user)
    }

    /// The names of the scenario's settings steps, in file order.
    pub(crate) fn settings_step_names(&self) -> Vec<String> {
        self.settings_config
            .steps
            .iter()
            .map(|step| step.name.clone())
            .collect()
    }

    /// Plays the settings step called `name`.
    pub(crate) fn run_settings_step(&self, name: &str) -> Result<(), SettingsScriptError> {
        let step = self
            .settings_config
            .steps
            .iter()
            .find(|step| step.name == name)
            .ok_or_else(|| SettingsScriptError::UnknownStep(name.to_owned()))?;
        if let Some(set) = &step.set {
            // Another device's write: what the scenario wrote is taken as is.
            let _ = self.patch_settings(&Value::Object(set.clone()));
        }
        if let Some(state) = &step.harvest {
            self.advance_harvest(state);
        }
        if let Some(message) = &step.refuse_next_write {
            self.lock().settings.refuse_next = Some(message.clone());
        }
        if let Some(by) = step.advance_ms {
            self.advance_clock(Duration::from_millis(by));
        }
        Ok(())
    }

    /// The scenario's clock, in Unix milliseconds.
    pub(crate) fn clock_ms(&self) -> u64 {
        self.lock().settings.clock_ms
    }

    pub(crate) fn set_clock_ms(&self, clock_ms: u64) {
        self.lock().settings.clock_ms = clock_ms;
    }

    pub(crate) fn advance_clock(&self, by: Duration) {
        let by = u64::try_from(by.as_millis()).unwrap_or(u64::MAX);
        let mut mutable = self.lock();
        mutable.settings.clock_ms = mutable.settings.clock_ms.saturating_add(by);
    }
}

/// `normalizeSyncedPreferencesSnapshot`: the snapshot to store, `null` for the empty one.
fn normalise_snapshot(value: &Value) -> Result<Value, Refused> {
    let encoded = match value {
        Value::Null => return Ok(Value::Null),
        Value::String(encoded) => encoded,
        _ => return Err(Refused::form("synced_preferences", "INVALID_FORMAT")),
    };
    let prefs = SyncedPreferences::decode(encoded).map_err(|_| {
        Refused::form_message(
            "synced_preferences",
            "INVALID_FORMAT",
            "invalid synced_preferences encoding",
        )
    })?;
    let bytes = prefs.to_bytes();
    if bytes.len() > SYNCED_PREFERENCES_MAX_BYTES {
        return Err(Refused::form_message(
            "synced_preferences",
            "TOO_LARGE",
            &format!("synced_preferences exceeds {SYNCED_PREFERENCES_MAX_BYTES} bytes"),
        ));
    }
    if bytes.is_empty() {
        Ok(Value::Null)
    } else {
        Ok(Value::String(encoded.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_empty_snapshot_hashes_as_zero_bytes() {
        let empty = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
        assert_eq!(snapshot_hash(&Value::Null), empty);
        assert_eq!(snapshot_hash(&json!("")), empty);
        assert_ne!(snapshot_hash(&json!("CgA=")), empty);
    }

    #[test]
    fn group_adds_keep_the_last_rule_that_matches() {
        assert_eq!(normalise_group_adds(EVERYONE | 1), EVERYONE);
        assert_eq!(normalise_group_adds(NOBODY | EVERYONE), NOBODY);
        assert_eq!(normalise_incoming_calls(EVERYONE | 1), EVERYONE | 1);
    }

    #[test]
    fn the_start_time_is_checked() {
        let config = SettingsConfig {
            now: "yesterday".to_owned(),
            ..SettingsConfig::default()
        };
        assert!(config.check().is_err());
        assert!(SettingsConfig::default().check().is_ok());
    }
}
