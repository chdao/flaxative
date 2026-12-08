//! Instance limits: the `limits` member of the discovery document and the resolution of one
//! limit for the signed-in user.
//!
//! Hand-written from the fork's `packages/limits/src/` (`LimitTypes.ts`, `LimitResolver.ts`,
//! `LimitRuleRuntime.ts`, `LimitDiffer.ts`), `packages/constants/src/LimitConfigMetadata.ts`
//! and the client's `fluxer_app/src/features/app/state/InstanceSnapshotStore.ts`
//! (`readInstanceLimits`).
//!
//! Two shapes reach a client:
//!
//! - the wire format of discovery (`version: 2` and a `defaultsHash`): each rule lists only
//!   the `overrides` that differ from the built-in defaults, and the client expands every rule
//!   over those defaults (`expandWireFormat`);
//! - the snapshot format: each rule lists its `limits` as they are.
//!
//! Only the defaults of the keys this client resolves are known here
//! ([`default_limit`]); resolving another key falls back to what the rules say. Where the
//! user's traits come from: `traits` of the current user (`LimitContext.build` in the
//! fork's `LimitResolverAdapter.ts`); unknown traits match nothing. The guild features are
//! those of the guild of the selected channel. The adapter of the fork turns a non-finite or
//! negative result into the caller's fallback and floors the rest; [`resolve`] returns the
//! raw value and leaves that to the caller.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde::de::{MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

/// Whether the user may stream above 720p30 (`1` = yes).
pub const FEATURE_HIGHER_VIDEO_QUALITY: &str = "feature_higher_video_quality";

/// Whether the user may have entrance sounds (`1` = yes; the app's fallback is 0).
pub const FEATURE_VOICE_ENTRANCE_SOUNDS: &str = "feature_voice_entrance_sounds";

/// Ceiling of a screen share's video bitrate, in bits per second.
pub const MAX_SCREEN_SHARE_BITRATE: &str = "max_screen_share_bitrate";

/// Whether the user may have an animated avatar (`1` = yes; the fork's default is 0).
pub const FEATURE_ANIMATED_AVATAR: &str = "feature_animated_avatar";

/// Whether the user may have a banner at all, animated or not (`1` = yes; default 0): the
/// original and the server use this one key for both (`BannerUploader.tsx:128-131`).
pub const FEATURE_ANIMATED_BANNER: &str = "feature_animated_banner";

/// Whether the user may give a community its own avatar, banner, bio and accent colour (`1` =
/// yes; default 0, `fork:packages/limits/src/LimitDefaults.ts:58`). Off, the server drops those
/// four members of `PATCH /guilds/{g}/members/@me` silently; nicknames and pronouns stay.
pub const FEATURE_PER_GUILD_PROFILES: &str = "feature_per_guild_profiles";

/// The longest bio the user may have, in UTF-16 units (default 320).
pub const MAX_BIO_LENGTH: &str = "max_bio_length";

/// The longest voice message, in whole seconds (default 1200, `MAX_VOICE_MESSAGE_DURATION`
/// of `LimitConstants.ts:74`; the recorder's `LimitResolver.resolve` fallback,
/// `VoiceMessageRecorder.tsx:164-167`).
pub const MAX_VOICE_MESSAGE_DURATION: &str = "max_voice_message_duration";

/// How many custom camera backgrounds the user may keep (camera backgrounds, #993; the
/// original's fallback is 1, `BackgroundImageGalleryModal.tsx:460`).
pub const MAX_CUSTOM_BACKGROUNDS: &str = "max_custom_backgrounds";

/// The traits of a user (`premium`, ...). Matched without regard to case.
pub type Traits = BTreeSet<String>;

/// Limit values of one rule, by key. Entries whose value is not a number are dropped when
/// read; whole numbers are written back as JSON integers.
pub type LimitValues = BTreeMap<String, f64>;

/// `limits` of the discovery document (`LimitConfigWireFormat`) or a snapshot of it
/// (`LimitConfigSnapshot`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LimitConfig {
    /// `2` for the wire format.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<u32>,
    /// The traits the instance knows.
    #[serde(default)]
    pub trait_definitions: Vec<String>,
    /// The rules, in the order the instance lists them.
    pub rules: Vec<LimitRule>,
    /// Hash of the server's defaults; present in the wire format.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub defaults_hash: Option<String>,
}

impl LimitConfig {
    /// The discovery wire format, whose rules carry `overrides` over the defaults
    /// (`'defaultsHash' in limits && limits.version === 2`).
    #[must_use]
    pub fn is_wire_format(&self) -> bool {
        self.version == Some(2) && self.defaults_hash.is_some()
    }

    /// The value `rule` sets for `key` once expanded: in the wire format its override, else
    /// the default; in the snapshot format its `limits` entry.
    fn rule_value(&self, rule: &LimitRule, key: &str) -> Option<f64> {
        if self.is_wire_format() {
            rule.overrides
                .as_ref()
                .and_then(|overrides| overrides.get(key).copied())
                .or_else(|| default_limit(key))
        } else {
            rule.limits
                .as_ref()
                .and_then(|limits| limits.get(key).copied())
        }
    }
}

/// One rule (`LimitRule`): when its filters match, it sets its values.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LimitRule {
    /// Unique identifier of the rule.
    pub id: String,
    /// When the rule applies; `None` or empty lists = always.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filters: Option<LimitFilter>,
    /// Snapshot format: the values the rule sets.
    #[serde(
        default,
        deserialize_with = "lenient_values",
        serialize_with = "write_values",
        skip_serializing_if = "Option::is_none"
    )]
    pub limits: Option<LimitValues>,
    /// Wire format: the values that differ from the defaults.
    #[serde(
        default,
        deserialize_with = "lenient_values",
        serialize_with = "write_values",
        skip_serializing_if = "Option::is_none"
    )]
    pub overrides: Option<LimitValues>,
}

/// `LimitFilter`: every listed trait and guild feature must be present.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LimitFilter {
    /// Traits the user must have (compared without case).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub traits: Option<Vec<String>>,
    /// Features the guild must have (compared exactly).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guild_features: Option<Vec<String>>,
}

impl LimitFilter {
    fn trait_count(&self) -> usize {
        self.traits.as_ref().map_or(0, Vec::len)
    }

    fn guild_feature_count(&self) -> usize {
        self.guild_features.as_ref().map_or(0, Vec::len)
    }

    /// `ruleMatches` of the fork.
    fn matches(&self, traits: &Traits, guild_features: &BTreeSet<String>) -> bool {
        let traits_ok = self.traits.as_ref().is_none_or(|required| {
            required.iter().all(|wanted| {
                traits
                    .iter()
                    .any(|have| have.to_lowercase() == wanted.to_lowercase())
            })
        });
        let features_ok = self.guild_features.as_ref().is_none_or(|required| {
            required
                .iter()
                .all(|wanted| guild_features.contains(wanted))
        });
        traits_ok && features_ok
    }
}

/// The client's default (`DEFAULT_RESTRICTED_LIMITS` of the fork) for the keys it resolves;
/// `None` for any other key.
#[must_use]
pub fn default_limit(key: &str) -> Option<f64> {
    match key {
        FEATURE_HIGHER_VIDEO_QUALITY | FEATURE_VOICE_ENTRANCE_SOUNDS => Some(0.0),
        // `MAX_SCREEN_SHARE_BITRATE` of `LimitConstants.ts`.
        MAX_SCREEN_SHARE_BITRATE => Some(9_000_000.0),
        // `DEFAULT_RESTRICTED_LIMITS` of `packages/limits/src/LimitDefaults.ts:45-61`;
        // `MAX_BIO_LENGTH` of `LimitConstants.ts`.
        FEATURE_ANIMATED_AVATAR | FEATURE_ANIMATED_BANNER | FEATURE_PER_GUILD_PROFILES => Some(0.0),
        MAX_BIO_LENGTH => Some(320.0),
        MAX_VOICE_MESSAGE_DURATION => Some(1200.0),
        // The gallery's `fallback: 1` (`BackgroundImageGalleryModal.tsx:460`).
        MAX_CUSTOM_BACKGROUNDS => Some(1.0),
        _ => None,
    }
}

/// Keys whose scope is `guild` in `LIMIT_KEY_SCOPES`: they never apply to a user.
const GUILD_SCOPED_KEYS: &[&str] = &[
    "emoji_max_size",
    "max_channels_per_category",
    "max_guild_channels",
    "max_guild_emojis",
    "max_guild_emojis_animated_more",
    "max_guild_emojis_animated",
    "max_guild_emojis_static_more",
    "max_guild_emojis_static",
    "max_guild_invites",
    "max_guild_members",
    "max_guild_roles",
    "max_guild_soundboard_sounds",
    "max_guild_stickers_more",
    "max_guild_stickers",
    "max_reactions_per_message",
    "max_users_per_message_reaction",
    "max_webhooks_per_channel",
    "max_webhooks_per_guild",
    "sticker_max_size",
];

/// The value of `key` for a user with `traits` in a guild with `guild_features`
/// (`resolveLimit` with the `user` evaluation context):
///
/// - start from [`default_limit`];
/// - visit the rules from the least to the most specific (number of trait and guild-feature
///   filters), keeping the instance's order among equals;
/// - skip a rule whose filters do not match, and a value that is not finite or negative;
/// - a rule without filters sets the value; a rule with filters raises it to its value
///   (the maximum of the current value, or 0, and its own).
///
/// `None` when nothing (default or rule) gives the key a value, and for guild-scoped keys.
#[must_use]
pub fn resolve(
    config: &LimitConfig,
    key: &str,
    traits: &Traits,
    guild_features: &BTreeSet<String>,
) -> Option<f64> {
    if GUILD_SCOPED_KEYS.contains(&key) {
        return None;
    }
    let mut rules: Vec<&LimitRule> = config.rules.iter().collect();
    // `sort_by_key` is stable: equal specificity keeps the instance's order.
    rules.sort_by_key(|rule| {
        rule.filters.as_ref().map_or(0, |filters| {
            filters.trait_count() + filters.guild_feature_count()
        })
    });
    let mut resolved = default_limit(key);
    for rule in rules {
        let filtered = rule
            .filters
            .as_ref()
            .is_some_and(|filters| filters.trait_count() > 0 || filters.guild_feature_count() > 0);
        if let Some(filters) = &rule.filters
            && !filters.matches(traits, guild_features)
        {
            continue;
        }
        let Some(value) = config
            .rule_value(rule, key)
            .filter(|value| value.is_finite() && *value >= 0.0)
        else {
            continue;
        };
        resolved = Some(if filtered {
            resolved.unwrap_or(0.0).max(value)
        } else {
            value
        });
    }
    resolved
}

/// Reads a map of limit values, keeping the entries whose value is a finite number. `null`
/// reads as `None`; anything but an object fails (and with it the limits, see
/// [`crate::models::WellKnown::limits`]).
fn lenient_values<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<LimitValues>, D::Error> {
    struct ValuesVisitor;

    impl<'de> Visitor<'de> for ValuesVisitor {
        type Value = Option<LimitValues>;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("a map of limit values")
        }

        fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
            Ok(None)
        }

        fn visit_none<E: serde::de::Error>(self) -> Result<Self::Value, E> {
            Ok(None)
        }

        fn visit_some<D: Deserializer<'de>>(
            self,
            deserializer: D,
        ) -> Result<Self::Value, D::Error> {
            deserializer.deserialize_any(self)
        }

        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
            let mut values = LimitValues::new();
            while let Some((key, value)) = map.next_entry::<String, Value>()? {
                if let Some(number) = value.as_f64().filter(|number| number.is_finite()) {
                    values.insert(key, number);
                }
            }
            Ok(Some(values))
        }
    }

    deserializer.deserialize_option(ValuesVisitor)
}

/// Writes limit values, whole numbers as JSON integers so that a document read from the
/// server is written back unchanged.
#[expect(
    clippy::ref_option,
    reason = "serde calls serialize_with with a reference to the field"
)]
fn write_values<S: Serializer>(
    values: &Option<LimitValues>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    let Some(values) = values else {
        return serializer.serialize_none();
    };
    let written: BTreeMap<&str, Value> = values
        .iter()
        .map(|(key, value)| (key.as_str(), number(*value)))
        .collect();
    written.serialize(serializer)
}

/// `value` as JSON: an integer when it is a whole number in range, otherwise a float.
fn number(value: f64) -> Value {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "only taken when the value is a whole number within i64"
    )]
    let whole = value as i64;
    #[expect(
        clippy::cast_precision_loss,
        reason = "comparison checks the round trip"
    )]
    if value.fract() == 0.0 && (whole as f64) == value && value.abs() < 9.0e15 {
        Value::from(whole)
    } else {
        Value::from(value)
    }
}
