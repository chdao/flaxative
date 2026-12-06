//! Readers for the parts of a large payload (`READY`, `GUILD_CREATE`, a call) where one entry
//! the client cannot read must cost that entry, not the payload: server data never panics the
//! client, and a single malformed guild member must not lose the session.
//!
//! What they drop is logged at `warn` with the element's type and the parse error, never with
//! the element itself.

use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer};
use serde_json::Value;

/// Reads a list, dropping (with a warning) the entries that do not parse; `null` or anything
/// that is not a list reads as empty.
pub(crate) fn lenient_vec<'de, D, T>(deserializer: D) -> Result<Vec<T>, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned,
{
    Ok(match Value::deserialize(deserializer)? {
        Value::Array(items) => items
            .into_iter()
            .filter_map(|item| match serde_json::from_value(item) {
                Ok(value) => Some(value),
                Err(error) => {
                    tracing::warn!(
                        element = std::any::type_name::<T>(),
                        %error,
                        "skipping a malformed list entry"
                    );
                    None
                }
            })
            .collect(),
        Value::Null => Vec::new(),
        _ => {
            tracing::warn!(
                element = std::any::type_name::<T>(),
                "expected a list; reading it as empty"
            );
            Vec::new()
        }
    })
}

/// Reads an optional nested object, giving `None` (with a warning) when it does not parse, and
/// `None` silently when it is absent or `null`.
pub(crate) fn lenient_option<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned,
{
    Ok(match Value::deserialize(deserializer)? {
        Value::Null => None,
        value => match serde_json::from_value(value) {
            Ok(value) => Some(value),
            Err(error) => {
                tracing::warn!(
                    element = std::any::type_name::<T>(),
                    %error,
                    "skipping a malformed object"
                );
                None
            }
        },
    })
}

/// Like [`lenient_vec`], for a list a partial payload may leave out: absent (with
/// `#[serde(default)]`) or `null` stays `None`, anything else reads as `Some` of the entries
/// that parse.
pub(crate) fn lenient_opt_vec<'de, D, T>(deserializer: D) -> Result<Option<Vec<T>>, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned,
{
    match Value::deserialize(deserializer)? {
        Value::Null => Ok(None),
        value => lenient_vec(value)
            .map(Some)
            .map_err(serde::de::Error::custom),
    }
}

/// Like [`lenient_vec`], for a list whose *presence* means something (a guild's `threads`):
/// with `#[serde(default)]` an absent key is `None`, and a present one, `null` included, is
/// `Some` of the entries that parse.
pub(crate) fn present_lenient_vec<'de, D, T>(deserializer: D) -> Result<Option<Vec<T>>, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned,
{
    lenient_vec(deserializer).map(Some)
}

/// Reads a string-keyed map, dropping (with a warning) the entries whose value does not parse;
/// `null` or anything that is not an object reads as empty.
pub(crate) fn lenient_map<'de, D, T>(
    deserializer: D,
) -> Result<std::collections::BTreeMap<String, T>, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned,
{
    Ok(match Value::deserialize(deserializer)? {
        Value::Object(entries) => entries
            .into_iter()
            .filter_map(|(key, value)| match serde_json::from_value(value) {
                Ok(value) => Some((key, value)),
                Err(error) => {
                    tracing::warn!(
                        element = std::any::type_name::<T>(),
                        %error,
                        "skipping a malformed map entry"
                    );
                    None
                }
            })
            .collect(),
        _ => std::collections::BTreeMap::new(),
    })
}

/// Like [`lenient_map`], for a map the server may send as `null`: absent (with
/// `#[serde(default)]`) or `null` is `None`.
pub(crate) fn lenient_opt_map<'de, D, T>(
    deserializer: D,
) -> Result<Option<std::collections::BTreeMap<String, T>>, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned,
{
    match Value::deserialize(deserializer)? {
        Value::Null => Ok(None),
        value => lenient_map(value)
            .map(Some)
            .map_err(serde::de::Error::custom),
    }
}

/// Reads a value the server sends as a plain scalar (a bitfield, a flag), giving the type's
/// default (with a warning) when it does not parse, and silently when it is `null`.
pub(crate) fn lenient_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Default + DeserializeOwned,
{
    lenient_option(deserializer).map(Option::unwrap_or_default)
}
