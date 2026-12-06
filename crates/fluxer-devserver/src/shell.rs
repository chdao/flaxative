//! What the desktop shell needs from the server beyond the other scenarios (Desktop shell
//! spec §5.4, §9; plan Task 41), the `shell` scenario's fixtures aside:
//!
//! - `afk_timeout` of `PATCH /users/@me/settings` validated as `UserSettingsUpdateRequest`
//!   does (`packages/schema/src/domains/user/UserRequestSchemas.ts:380`: an integer, 60–600;
//!   `fluxer_api/src/api/ZodErrorMap.ts` makes a range or type error `INVALID_FORMAT`).
//! - `PATCH /users/@me` with `mention_flags`, the account-wide reply mention preference
//!   (`UserRequestSchemas.ts:108`, `MentionReplyPreferencesSchema`: 0, 1 or 2;
//!   `fluxer_api/src/api/user/services/UserAccountProfileService.ts:117`). The answer and the
//!   `USER_UPDATE` it causes (`user/services/PartialUserChangePropagation.ts:54`) are the
//!   private user, which omits `mention_flags` when it is 0 (`user/UserMappers.ts:120`). The
//!   profile members of that request are handed on to `profile_edit.rs`, which validates and
//!   applies them with `mention_flags` (`World::patch_me`); the others (email, password, …)
//!   are ignored.

use serde_json::{Map, Value};

use crate::chat::Refused;
use crate::scenario::World;

/// The server's English message of `INVALID_FORMAT`
/// (`packages/errors/src/i18n/weblate/messages.json`).
const INVALID_FORMAT: &str = "The provided value is in an invalid format.";

/// Bounds of `afk_timeout`, in seconds (`UserRequestSchemas.ts:380`).
const AFK_TIMEOUT: std::ops::RangeInclusive<i64> = 60..=600;
/// Values of `mention_flags`: `NO_PREFERENCE`, `PREFER_MENTION`, `PREFER_NO_MENTION`
/// (`packages/constants/src/UserConstants.ts` `MentionReplyPreferences`).
const MENTION_FLAGS: std::ops::RangeInclusive<u64> = 0..=2;

fn invalid_format(path: &'static str) -> Refused {
    Refused::form_message(path, "INVALID_FORMAT", INVALID_FORMAT)
}

/// Checks the fields of a `PATCH /users/@me/settings` this module validates; the others are
/// stored as sent.
pub(crate) fn check_settings_patch(changes: &Map<String, Value>) -> Result<(), Refused> {
    if let Some(value) = changes.get("afk_timeout")
        && !value
            .as_i64()
            .is_some_and(|seconds| AFK_TIMEOUT.contains(&seconds))
    {
        return Err(invalid_format("afk_timeout"));
    }
    Ok(())
}

/// Sets or removes `mention_flags` of a private user, as the server writes it: absent at 0.
pub(crate) fn overlay_user(user: &mut Value, mention_flags: u64) {
    let Some(fields) = user.as_object_mut() else {
        return;
    };
    if mention_flags == 0 {
        fields.remove("mention_flags");
    } else {
        fields.insert("mention_flags".to_owned(), Value::from(mention_flags));
    }
}

/// The `mention_flags` of the `READY` user, 0 when absent or unreadable.
pub(crate) fn initial_mention_flags(user: &Value) -> u64 {
    user.get("mention_flags")
        .and_then(Value::as_u64)
        .filter(|flags| MENTION_FLAGS.contains(flags))
        .unwrap_or(0)
}

/// `mention_flags` of a `PATCH /users/@me`, validated: `None` when absent.
pub(crate) fn mention_flags(changes: &Map<String, Value>) -> Result<Option<u64>, Refused> {
    match changes.get("mention_flags") {
        None => Ok(None),
        Some(value) => value
            .as_u64()
            .filter(|flags| MENTION_FLAGS.contains(flags))
            .map(Some)
            .ok_or_else(|| invalid_format("mention_flags")),
    }
}

impl World {
    /// `GET /users/@me`: the user of `READY`, with the changes made since (`mention_flags`
    /// here, the profile members in `profile_edit.rs`).
    pub(crate) fn current_user(&self) -> Value {
        self.user_now(&self.lock())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn settings(value: Value) -> Result<(), Refused> {
        check_settings_patch(json!({ "afk_timeout": value }).as_object().unwrap())
    }

    #[test]
    fn afk_timeout_bounds_are_the_schemas() {
        for accepted in [60, 300, 600] {
            assert!(settings(json!(accepted)).is_ok(), "{accepted}");
        }
        for refused in [json!(59), json!(601), json!(1.5), json!("300"), Value::Null] {
            let error = settings(refused.clone()).unwrap_err();
            assert_eq!(
                error.field,
                Some(("afk_timeout", "INVALID_FORMAT")),
                "{refused}"
            );
        }
        assert!(check_settings_patch(json!({"theme": "dark"}).as_object().unwrap()).is_ok());
    }

    #[test]
    fn mention_flags_are_absent_at_zero() {
        let mut user = json!({"id": "1", "mention_flags": 2});
        overlay_user(&mut user, 0);
        assert!(user.get("mention_flags").is_none());
        overlay_user(&mut user, 1);
        assert_eq!(user["mention_flags"], 1);
        assert_eq!(initial_mention_flags(&user), 1);
        assert_eq!(initial_mention_flags(&json!({"mention_flags": 9})), 0);
        assert_eq!(initial_mention_flags(&json!({})), 0);
    }
}
