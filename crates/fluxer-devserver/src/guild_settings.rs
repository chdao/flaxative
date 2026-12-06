//! The user's notification settings per guild (and for DMs, `guild_id: null`): `READY`'s
//! `user_guild_settings`, and `PATCH /users/@me/guilds/{guild_id|@me}/settings` validated and
//! applied as the fork's API does (`UserAccountSettingsService.updateGuildSettings`,
//! `fluxer_api/src/api/user/services/UserAccountSettingsService.ts:300-375`; request schema
//! `UserGuildSettingsUpdateRequest`, `packages/schema/src/domains/user/UserRequestSchemas.ts:449-497`):
//! scalars are partial, `channel_overrides` replaces the whole map (`null` clears it), and the
//! whole object comes back and goes out as `USER_GUILD_SETTINGS_UPDATE`.

use std::collections::BTreeMap;

use fluxer_proto::{Snowflake, Timestamp};
use serde_json::{Map, Value, json};

use crate::chat::{Refused, snowflake};
use crate::scenario::World;

/// `UserNotificationSettings.INHERIT`, the level of a new row and of a new override.
const INHERIT: u64 = 3;

/// Every scope's settings as they are now, keyed by guild (`None`: DMs).
#[derive(Debug, Default)]
pub(crate) struct GuildSettings {
    rows: BTreeMap<Option<Snowflake>, Value>,
}

impl GuildSettings {
    /// The rows of `READY`'s `user_guild_settings`.
    pub(crate) fn load(ready: &Value) -> Self {
        let mut rows = BTreeMap::new();
        for row in ready["user_guild_settings"]
            .as_array()
            .into_iter()
            .flatten()
        {
            rows.insert(snowflake(&row["guild_id"]), row.clone());
        }
        Self { rows }
    }

    /// `user_guild_settings` of a `READY` sent now.
    pub(crate) fn ready(&self) -> Value {
        Value::Array(self.rows.values().cloned().collect())
    }
}

/// Sets `end_time` of the mute of `channel` in `guild`'s settings to `at` (a scenario's
/// `[[dailyuse.expiring_mute]]`, made relative to when the server starts). `false` when the
/// override has no mute config.
pub(crate) fn set_mute_end(
    ready: &mut Value,
    guild: Snowflake,
    channel: Snowflake,
    at: Timestamp,
) -> bool {
    let Some(rows) = ready["user_guild_settings"].as_array_mut() else {
        return false;
    };
    let Some(row) = rows
        .iter_mut()
        .find(|row| snowflake(&row["guild_id"]) == Some(guild))
    else {
        return false;
    };
    let config = &mut row["channel_overrides"][channel.to_string()]["mute_config"];
    if !config.is_object() {
        return false;
    }
    config["end_time"] = json!(at.to_string());
    true
}

/// A new row, as the server starts one (`UserAccountSettingsService.ts:308-322`).
fn default_row(guild: Option<Snowflake>) -> Value {
    json!({
        "guild_id": guild,
        "message_notifications": INHERIT,
        "muted": false,
        "mute_config": null,
        "mobile_push": true,
        "suppress_everyone": false,
        "suppress_roles": false,
        "hide_muted_channels": false,
        "channel_overrides": null,
        "unread_badges": null,
        "version": 0,
    })
}

fn invalid(path: &'static str) -> Refused {
    Refused::form(path, "INVALID_FORMAT")
}

/// A notification level of `UserNotificationSettingsSchema` (0 to 3).
fn level(value: &Value, path: &'static str) -> Result<Value, Refused> {
    value
        .as_u64()
        .filter(|level| *level <= INHERIT)
        .map(|level| json!(level))
        .ok_or_else(|| invalid(path))
}

/// `null` or an optional level.
fn nullable_level(value: Option<&Value>, path: &'static str) -> Result<Value, Refused> {
    match value {
        None | Some(Value::Null) => Ok(Value::Null),
        Some(value) => level(value, path),
    }
}

fn boolean(value: &Value, path: &'static str) -> Result<Value, Refused> {
    value
        .as_bool()
        .map(Value::Bool)
        .ok_or_else(|| invalid(path))
}

/// `MuteConfigSchema`: `null`, or `{end_time?, selected_time_window}`, stored with `end_time`
/// written (`null` when left out).
fn mute_config(value: Option<&Value>, path: &'static str) -> Result<Value, Refused> {
    match value {
        None | Some(Value::Null) => Ok(Value::Null),
        Some(Value::Object(config)) => {
            let end_time = match config.get("end_time") {
                None | Some(Value::Null) => Value::Null,
                Some(Value::String(text)) if text.parse::<Timestamp>().is_ok() => json!(text),
                Some(_) => return Err(invalid(path)),
            };
            let window = config
                .get("selected_time_window")
                .and_then(Value::as_i64)
                .filter(|window| i32::try_from(*window).is_ok())
                .ok_or_else(|| invalid(path))?;
            Ok(json!({"end_time": end_time, "selected_time_window": window}))
        }
        Some(_) => Err(invalid(path)),
    }
}

/// One override of `channel_overrides` (`ChannelOverrideSchema`): `collapsed`,
/// `message_notifications` and `muted` are required. `flags` the client sends are kept, else
/// the stored ones (the server keeps them for a client that cannot write them).
fn channel_override(value: &Value, previous: Option<&Value>) -> Result<Value, Refused> {
    const PATH: &str = "channel_overrides";
    let Some(fields) = value.as_object() else {
        return Err(invalid(PATH));
    };
    let required = |key: &str| fields.get(key).ok_or_else(|| invalid(PATH));
    let mut stored = Map::new();
    stored.insert(
        "collapsed".to_owned(),
        boolean(required("collapsed")?, PATH)?,
    );
    stored.insert(
        "message_notifications".to_owned(),
        level(required("message_notifications")?, PATH)?,
    );
    stored.insert("muted".to_owned(), boolean(required("muted")?, PATH)?);
    stored.insert(
        "mute_config".to_owned(),
        mute_config(fields.get("mute_config"), PATH)?,
    );
    stored.insert(
        "unread_badges".to_owned(),
        nullable_level(fields.get("unread_badges"), PATH)?,
    );
    let flags = match fields.get("flags") {
        Some(flags) => Some(
            flags
                .as_i64()
                .filter(|flags| i32::try_from(*flags).is_ok())
                .ok_or_else(|| invalid(PATH))?,
        ),
        None => previous.and_then(|previous| previous["flags"].as_i64()),
    };
    if let Some(flags) = flags.filter(|flags| *flags != 0) {
        stored.insert("flags".to_owned(), json!(flags));
    }
    Ok(Value::Object(stored))
}

/// `row` with the request `body` applied, or why the body is refused.
fn apply(row: &Value, body: &Value) -> Result<Value, Refused> {
    let Some(changes) = body.as_object() else {
        return Err(invalid("settings"));
    };
    let mut row = row.clone();
    for (key, value) in changes {
        match key.as_str() {
            "message_notifications" => row[key] = level(value, "message_notifications")?,
            "muted"
            | "mobile_push"
            | "suppress_everyone"
            | "suppress_roles"
            | "hide_muted_channels" => row[key] = boolean(value, "settings")?,
            "mute_config" => row[key] = mute_config(Some(value), "mute_config")?,
            "unread_badges" => row[key] = nullable_level(Some(value), "unread_badges")?,
            "channel_overrides" => {
                let previous = row["channel_overrides"].clone();
                let overrides = match value {
                    Value::Null => Map::new(),
                    Value::Object(overrides) => {
                        let mut stored = Map::new();
                        for (channel, settings) in overrides {
                            if channel.parse::<Snowflake>().is_err() {
                                return Err(invalid("channel_overrides"));
                            }
                            stored.insert(
                                channel.clone(),
                                channel_override(settings, previous.get(channel))?,
                            );
                        }
                        stored
                    }
                    _ => return Err(invalid("channel_overrides")),
                };
                row[key] = if overrides.is_empty() {
                    Value::Null
                } else {
                    Value::Object(overrides)
                };
            }
            // The schema strips what it does not know.
            _ => {}
        }
    }
    Ok(row)
}

impl World {
    /// `PATCH /users/@me/guilds/{guild}/settings` (`guild` `None`: `@me`, the DMs).
    pub(crate) fn patch_guild_settings(
        &self,
        guild: Option<Snowflake>,
        body: &Value,
    ) -> Result<Value, Refused> {
        let row = {
            let mut mutable = self.lock();
            let rows = &mut mutable.guild_settings.rows;
            let current = rows
                .get(&guild)
                .cloned()
                .unwrap_or_else(|| default_row(guild));
            let mut row = apply(&current, body)?;
            row["version"] = json!(current["version"].as_u64().unwrap_or(0) + 1);
            rows.insert(guild, row.clone());
            row
        };
        self.dispatch("USER_GUILD_SETTINGS_UPDATE", row.clone());
        Ok(row)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row() -> Value {
        json!({
            "guild_id": "1",
            "message_notifications": 0,
            "muted": false,
            "mute_config": null,
            "mobile_push": true,
            "suppress_everyone": false,
            "suppress_roles": false,
            "hide_muted_channels": false,
            "channel_overrides": {
                "2": {"collapsed": true, "message_notifications": 3, "muted": false,
                      "mute_config": null, "unread_badges": null, "flags": 16384},
                "3": {"collapsed": false, "message_notifications": 3, "muted": true,
                      "mute_config": null, "unread_badges": null},
            },
            "unread_badges": null,
            "version": 7,
        })
    }

    #[test]
    fn scalars_are_partial_and_overrides_whole() {
        let patched = apply(&row(), &json!({"muted": true})).unwrap();
        assert_eq!(patched["muted"], true);
        assert_eq!(patched["channel_overrides"], row()["channel_overrides"]);

        let patched = apply(
            &row(),
            &json!({"channel_overrides": {"2": {"collapsed": false, "message_notifications": 1, "muted": false}}}),
        )
        .unwrap();
        let overrides = patched["channel_overrides"].as_object().unwrap();
        assert_eq!(overrides.len(), 1);
        // The stored flags survive a client that does not send them.
        assert_eq!(overrides["2"]["flags"], 16384);
        assert_eq!(overrides["2"]["mute_config"], Value::Null);

        let cleared = apply(&row(), &json!({"channel_overrides": {}})).unwrap();
        assert_eq!(cleared["channel_overrides"], Value::Null);
    }

    #[test]
    fn refused_bodies() {
        for body in [
            json!([]),
            json!({"message_notifications": 4}),
            json!({"muted": 1}),
            json!({"mute_config": {"end_time": "soon", "selected_time_window": 1}}),
            json!({"mute_config": {"end_time": null}}),
            json!({"channel_overrides": {"2": {"muted": true}}}),
            json!({"channel_overrides": [1]}),
        ] {
            assert!(apply(&row(), &body).is_err(), "{body}");
        }
    }
}
