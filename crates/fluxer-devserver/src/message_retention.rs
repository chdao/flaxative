//! Message retention (#1589): a server of Charles's fork that deletes old messages and says so
//! in its discovery document (`features.message_retention`; READY says nothing), and takes
//! `message_retention_seconds` in `PATCH /guilds/{g}` and `PATCH /channels/{c}`, as the contract
//! of #1589 and the fork's server say:
//!
//! - the guild: `null` is off, else one of [`MESSAGE_RETENTION_CHOICES`];
//! - a channel with messages (text, announcement, voice, forum, media): `null` is the
//!   community's, `0` is off, else one of [`MESSAGE_RETENTION_CHOICES`]; a category or link
//!   channel ignores the key;
//! - any other value (a guild's `0` included) is a 400 (`INVALID_FORM_BODY`, the field's
//!   `MESSAGE_RETENTION_INVALID_DURATION`).
//!
//! The field is on every guild and channel with messages (`null` included), as the fork sends
//! it. The value is stored on the guild's properties or the channel and echoed in the answer, in
//! `GUILD_UPDATE` / `CHANNEL_UPDATE` and in later READYs. Nothing is deleted: the devserver has
//! no clock for that, and the deletes the fork sends are ordinary `MESSAGE_DELETE` /
//! `MESSAGE_DELETE_BULK`, which the scenario timeline already plays. A server without the
//! capability (the scenario's `message_retention`, off by default) ignores the key, as the
//! fork before it does.

use fluxer_proto::models::{
    FEATURE_MESSAGE_RETENTION, MESSAGE_RETENTION_CHOICES, is_message_retention,
};
use serde_json::{Value, json};

use crate::chat::Refused;

/// The field, on the guild, the channel and their PATCH bodies.
pub(crate) const FIELD: &str = "message_retention_seconds";

/// The channel types that carry the field (text, voice, announcement, stage, forum, media).
const WITH_MESSAGES: [u64; 6] = [0, 2, 5, 13, 15, 16];

/// `features.message_retention` in discovery: the capability (READY says nothing).
pub(crate) fn announce(well_known: &mut Value) {
    well_known["features"][FEATURE_MESSAGE_RETENTION] = json!(true);
}

/// Whether a channel of type `kind` carries the field.
pub(crate) fn has_messages(kind: u64) -> bool {
    WITH_MESSAGES.contains(&kind)
}

/// The field on every guild of `ready` and on its channels with messages, `null` where the
/// fixture has none, as the fork always sends it.
pub(crate) fn fill(ready: &mut Value) {
    for guild in ready
        .get_mut("guilds")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        if let Some(properties) = guild.get_mut("properties").and_then(Value::as_object_mut) {
            properties.entry(FIELD).or_insert(Value::Null);
        }
        for channel in guild
            .get_mut("channels")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            let messages = channel["type"].as_u64().is_some_and(has_messages);
            if messages && let Some(channel) = channel.as_object_mut() {
                channel.entry(FIELD).or_insert(Value::Null);
            }
        }
    }
}

fn refused() -> Refused {
    Refused::form_message(
        FIELD,
        "MESSAGE_RETENTION_INVALID_DURATION",
        &format!(
            "Must be null or one of {}.",
            MESSAGE_RETENTION_CHOICES
                .iter()
                .map(u32::to_string)
                .collect::<Vec<_>>()
                .join(", ")
        ),
    )
}

/// A guild's value as sent: `null` (off) or one of the choices.
pub(crate) fn guild_value(value: &Value) -> Result<Value, Refused> {
    match value {
        Value::Null => Ok(Value::Null),
        value => match value
            .as_u64()
            .and_then(|seconds| u32::try_from(seconds).ok())
        {
            Some(seconds) if is_message_retention(seconds) => Ok(json!(seconds)),
            _ => Err(refused()),
        },
    }
}

/// A channel's value as sent: `null` (the community's), `0` (off) or one of the choices.
pub(crate) fn channel_value(value: &Value) -> Result<Value, Refused> {
    match value {
        Value::Null => Ok(Value::Null),
        value => match value
            .as_u64()
            .and_then(|seconds| u32::try_from(seconds).ok())
        {
            Some(0) => Ok(json!(0)),
            Some(seconds) if is_message_retention(seconds) => Ok(json!(seconds)),
            _ => Err(refused()),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values() {
        assert_eq!(guild_value(&Value::Null).unwrap(), Value::Null);
        assert_eq!(guild_value(&json!(86_400)).unwrap(), json!(86_400));
        assert!(guild_value(&json!(0)).is_err(), "off is null on a guild");
        assert!(guild_value(&json!(3_600)).is_err());
        assert!(guild_value(&json!("86400")).is_err());
        assert!(guild_value(&json!(-1)).is_err());
        assert_eq!(channel_value(&json!(0)).unwrap(), json!(0));
        assert_eq!(channel_value(&Value::Null).unwrap(), Value::Null);
        assert_eq!(
            channel_value(&json!(31_536_000)).unwrap(),
            json!(31_536_000)
        );
        assert!(channel_value(&json!(31_536_001)).is_err());
        assert!(channel_value(&json!(1.5)).is_err());
    }
}
