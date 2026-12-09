//! The `READY` dispatch and the per-guild snapshot it shares with `GUILD_CREATE`.

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use std::collections::HashMap;

use super::voice::VoiceState;
use crate::lenient::{lenient_option, lenient_vec, present_lenient_vec};
use crate::models::{
    Channel, FavoriteMeme, Guild, GuildEmoji, GuildMember, GuildSticker, Presence, ReadState,
    Relationship, Role, UserGuildSettings, UserPartial, UserPrivate, UserSettings,
};
use crate::snowflake::Snowflake;
use crate::timestamp::Timestamp;

/// `d` of `READY` (`ReadyPayload` in the fork's `GatewayReady.ts`). Only `session_id`, `user`
/// and `guilds` are required; everything else defaults to empty, as the server may leave it out.
///
/// The server deduplicates users: `guilds[].members[].user` is a [`UserRef`](crate::UserRef)
/// reference (`{"id"}`) and the full users are in [`users`](Self::users) (the logged-in user is
/// in [`user`](Self::user)). [`ReadyPayload::resolve_users`] puts them back.
///
/// Every list is read leniently: an entry that does not parse is dropped with a warning, so
/// one malformed guild, channel, member or user costs that entry and not the session.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReadyPayload {
    /// Identifies the session in `RESUME`.
    pub session_id: String,
    /// One snapshot per guild the user is in; unavailable ones are stubs.
    #[serde(deserialize_with = "lenient_vec")]
    pub guilds: Vec<GuildReadyData>,
    /// The logged-in user.
    pub user: UserPrivate,
    /// DMs and group DMs.
    #[serde(default, deserialize_with = "lenient_vec")]
    pub private_channels: Vec<Channel>,
    /// The full users the rest of the payload refers to by id: guild members, DM recipients,
    /// relationships. Without the logged-in user.
    #[serde(default, deserialize_with = "lenient_vec")]
    pub users: Vec<UserPartial>,
    /// The user's synced settings.
    #[serde(default)]
    pub user_settings: UserSettings,
    /// The user's notification settings: one per guild that has any, and one with no
    /// `guild_id` for DMs (`fluxer_api/src/api/rpc/RpcService.ts:1128-1154`). An entry that
    /// does not parse is dropped.
    #[serde(default, deserialize_with = "lenient_vec")]
    pub user_guild_settings: Vec<UserGuildSettings>,
    /// Per-channel read markers.
    #[serde(default, deserialize_with = "lenient_vec")]
    pub read_states: Vec<ReadState>,
    /// Presences outside any guild (friends, DM recipients).
    #[serde(default, deserialize_with = "lenient_vec")]
    pub presences: Vec<Presence>,
    /// Friends, blocks and pending requests. In `READY` an entry has the other user's id as
    /// `id` and no `user`: that user is in [`users`](Self::users).
    #[serde(default, deserialize_with = "lenient_vec")]
    pub relationships: Vec<Relationship>,
    /// Channel ids of pinned DMs, in display order.
    #[serde(default, deserialize_with = "lenient_vec")]
    pub pinned_dms: Vec<Snowflake>,
    /// The user's saved media (`favorite_memes`, `fluxer_api/src/api/rpc/RpcService.ts:1164`,
    /// read by the original in `GatewayReady.ts:150`).
    #[serde(default, deserialize_with = "lenient_vec")]
    pub favorite_memes: Vec<FavoriteMeme>,
    /// What this gateway supports beyond the base protocol (`gateway_features`, new with the
    /// server branch `feature/presence-activities`: `session_ready_dispatch.erl:154,159-161`),
    /// e.g. [`GATEWAY_FEATURE_PRESENCE_ACTIVITIES`]. Missing on an older gateway. Read
    /// leniently: anything that is not an array is empty, and entries that are not strings
    /// are skipped. Left off when empty.
    #[serde(
        default,
        deserialize_with = "strings",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub gateway_features: Vec<String>,
}

/// The entry of [`ReadyPayload::gateway_features`] that says the gateway accepts and
/// publishes `activities` in presence.
pub const GATEWAY_FEATURE_PRESENCE_ACTIVITIES: &str = "presence_activities";

/// The entry of [`ReadyPayload::gateway_features`] that says the server has member cosmetics.
pub const GATEWAY_FEATURE_MEMBER_COSMETICS: &str = "member_cosmetics";

/// The entry of [`ReadyPayload::gateway_features`] that says the server has personal name
/// banners (personal name banners spec §5.7). The gateway lists it only when the API opted in.
pub const GATEWAY_FEATURE_PERSONAL_NAMEPLATES: &str = "personal_nameplates";

/// The entry of [`ReadyPayload::gateway_features`] that says the server has flag banners
/// (flag banners, #1528): members may wear a country's flag, drawn by the client.
pub const GATEWAY_FEATURE_FLAG_BANNERS: &str = "flag_banners";

/// The entry of [`ReadyPayload::gateway_features`] that says the server has community tags
/// (#1530).
pub const GATEWAY_FEATURE_GUILD_TAGS: &str = "guild_tags";

/// The entry of [`ReadyPayload::gateway_features`] that says a community may set
/// `nameplate_flags` bits 1 (`HIDE_EXTERNAL`) and 4 (`NO_WEAR_ELSEWHERE`), and that "Use in
/// all communities" is kept for communities joined later (#1541).
pub const GATEWAY_FEATURE_NAMEPLATE_SWITCHES: &str = "nameplate_switches_external";

/// The entry of [`ReadyPayload::gateway_features`] that says the server has game icons
/// (game icons spec §5.3).
pub const GATEWAY_FEATURE_GAME_ICONS: &str = "game_icons";

/// The entry of [`ReadyPayload::gateway_features`] that says the server counts unread messages
/// and puts `unread_count` on READY's read states (unread counts spec §5.1).
pub const GATEWAY_FEATURE_UNREAD_COUNTS: &str = "unread_counts";

/// The entry of [`ReadyPayload::gateway_features`] that says the server has preset name banners
/// (preset banners spec §4.4): members may wear one of the fork's built-in banners, drawn by the
/// client. An opt-in the gateway lists only when the API names it.
pub const GATEWAY_FEATURE_PRESET_BANNERS: &str = "preset_banners";

/// Reads a list of strings, skipping what is not one; anything that is not a list is empty.
fn strings<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<String>, D::Error> {
    Ok(match Value::deserialize(deserializer)? {
        Value::Array(items) => items
            .into_iter()
            .filter_map(|item| match item {
                Value::String(text) => Some(text),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    })
}

/// One guild as the gateway sends it in `READY.guilds` and in `GUILD_CREATE`
/// (`GuildReadyData` in the fork's `GatewayGuildTypes.ts`).
///
/// The guild object proper is nested under `properties`; its channels, roles and members are
/// siblings of it, not members of it. A guild the server cannot load arrives as
/// `{"id": "...", "unavailable": true}` and nothing else, which is why `properties` is an
/// `Option` and the lists default to empty: one unavailable guild must not fail the `READY`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GuildReadyData {
    /// The guild id.
    pub id: Snowflake,
    /// The guild object, without `roles` and `channels`. `None` for an unavailable guild, and
    /// (with a warning) for one whose guild object does not parse.
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub properties: Option<Guild>,
    /// Every channel of the guild.
    #[serde(default, deserialize_with = "lenient_vec")]
    pub channels: Vec<Channel>,
    /// The members the server chose to include (at least the user's own). In `READY` their
    /// `user` is a reference into `READY.users`.
    #[serde(default, deserialize_with = "lenient_vec")]
    pub members: Vec<GuildMember>,
    /// Every role, `@everyone` (whose id is the guild id) included.
    #[serde(default, deserialize_with = "lenient_vec")]
    pub roles: Vec<Role>,
    /// Total member count.
    #[serde(default)]
    pub member_count: u64,
    /// Members currently online, when the server reports it.
    #[serde(default)]
    pub online_count: Option<u64>,
    /// Presences of the included members.
    #[serde(default, deserialize_with = "lenient_vec")]
    pub presences: Vec<Presence>,
    /// Everyone in a voice channel of the guild, one entry per connection. An entry the
    /// client cannot read is dropped; it must not fail the guild, let alone the `READY`.
    #[serde(default, deserialize_with = "lenient_vec")]
    pub voice_states: Vec<VoiceState>,
    /// When the user joined.
    #[serde(default)]
    pub joined_at: Option<Timestamp>,
    /// Whether the guild is unavailable.
    #[serde(default)]
    pub unavailable: bool,
    /// Custom emoji. One that does not parse is dropped.
    #[serde(default, deserialize_with = "lenient_vec")]
    pub emojis: Vec<GuildEmoji>,
    /// Stickers. One that does not parse is dropped.
    #[serde(default, deserialize_with = "lenient_vec")]
    pub stickers: Vec<GuildSticker>,
    /// The threads the user has joined. The key's presence is what turns threads on for the
    /// guild (`fluxer_app/src/features/threads/state/ThreadGuilds.ts:63`): `None` when absent,
    /// `Some` (possibly empty) when present, `null` included.
    #[serde(
        default,
        deserialize_with = "present_lenient_vec",
        skip_serializing_if = "Option::is_none"
    )]
    pub threads: Option<Vec<Channel>>,
}

impl ReadyPayload {
    /// The gateway accepts and publishes `activities` in presence: `gateway_features` lists
    /// [`GATEWAY_FEATURE_PRESENCE_ACTIVITIES`]. Replaces the discovery document's flag
    /// ([`WellKnown::presence_activities`](crate::models::WellKnown::presence_activities))
    /// on every READY (game activity spec §5.1): a READY without the list is not supported.
    #[must_use]
    pub fn presence_activities(&self) -> bool {
        self.gateway_features
            .iter()
            .any(|feature| feature == GATEWAY_FEATURE_PRESENCE_ACTIVITIES)
    }

    /// The server has member cosmetics: `gateway_features` lists
    /// [`GATEWAY_FEATURE_MEMBER_COSMETICS`]. Replaces the discovery document's flag
    /// ([`WellKnown::member_cosmetics`](crate::models::WellKnown::member_cosmetics)) on every
    /// READY: a READY without the list is not supported.
    #[must_use]
    pub fn member_cosmetics(&self) -> bool {
        self.gateway_features
            .iter()
            .any(|feature| feature == GATEWAY_FEATURE_MEMBER_COSMETICS)
    }

    /// The server has game icons: `gateway_features` lists [`GATEWAY_FEATURE_GAME_ICONS`].
    /// Replaces the discovery document's flag
    /// ([`WellKnown::game_icons`](crate::models::WellKnown::game_icons)) on every READY: a
    /// READY without the list is not supported.
    #[must_use]
    pub fn game_icons(&self) -> bool {
        self.gateway_features
            .iter()
            .any(|feature| feature == GATEWAY_FEATURE_GAME_ICONS)
    }

    /// The server has personal name banners: `gateway_features` lists
    /// [`GATEWAY_FEATURE_PERSONAL_NAMEPLATES`]. Only a READY of a live connection grants it
    /// (`flaxative_core::Session::personal_nameplates`); discovery's flag
    /// ([`WellKnown::personal_nameplates`](crate::models::WellKnown::personal_nameplates)) is
    /// only reported.
    #[must_use]
    pub fn personal_nameplates(&self) -> bool {
        self.gateway_features
            .iter()
            .any(|feature| feature == GATEWAY_FEATURE_PERSONAL_NAMEPLATES)
    }

    /// The server has flag banners: `gateway_features` lists [`GATEWAY_FEATURE_FLAG_BANNERS`].
    /// As for personal name banners, only a READY of a live connection grants it
    /// (`flaxative_core::Session::flag_banners`); discovery's flag
    /// ([`WellKnown::flag_banners`](crate::models::WellKnown::flag_banners)) is only reported.
    #[must_use]
    pub fn flag_banners(&self) -> bool {
        self.gateway_features
            .iter()
            .any(|feature| feature == GATEWAY_FEATURE_FLAG_BANNERS)
    }

    /// Whether this READY lists `preset_banners` (preset banners spec §4.4): the server has
    /// preset name banners. As [`flag_banners`](Self::flag_banners), only a live READY's answer
    /// counts (`flaxative_core::Session::preset_banners`); discovery's flag
    /// ([`WellKnown::preset_banners`](crate::models::WellKnown::preset_banners)) is only
    /// reported.
    #[must_use]
    pub fn preset_banners(&self) -> bool {
        self.gateway_features
            .iter()
            .any(|feature| feature == GATEWAY_FEATURE_PRESET_BANNERS)
    }

    /// Whether this READY lists `guild_tags` (#1530): the server has community tags. As
    /// [`flag_banners`](Self::flag_banners), only a live READY's answer counts
    /// (`flaxative_core::Session::guild_tags`).
    #[must_use]
    pub fn guild_tags(&self) -> bool {
        self.gateway_features
            .iter()
            .any(|feature| feature == GATEWAY_FEATURE_GUILD_TAGS)
    }

    /// Whether this READY lists `nameplate_switches_external` (#1541): the community banner
    /// switches. As [`flag_banners`](Self::flag_banners), only a live READY's answer counts
    /// (`flaxative_core::Session::nameplate_switches`).
    #[must_use]
    pub fn nameplate_switches(&self) -> bool {
        self.gateway_features
            .iter()
            .any(|feature| feature == GATEWAY_FEATURE_NAMEPLATE_SWITCHES)
    }

    /// Whether this READY lists `unread_counts` (unread counts spec §5.1): the server counts
    /// unread messages. As [`guild_tags`](Self::guild_tags), only a live READY's answer counts
    /// (`flaxative_core::Session::unread_counts`).
    #[must_use]
    pub fn unread_counts(&self) -> bool {
        self.gateway_features
            .iter()
            .any(|feature| feature == GATEWAY_FEATURE_UNREAD_COUNTS)
    }

    /// Replaces every member's user reference (`{"id"}`) with the full user from
    /// [`users`](Self::users) or [`user`](Self::user). A reference to a user that is in
    /// neither stays a reference.
    pub fn resolve_users(&mut self) {
        let mut by_id: HashMap<Snowflake, &UserPartial> =
            self.users.iter().map(|user| (user.id, user)).collect();
        let me = self.user.partial();
        by_id.insert(me.id, &me);
        for guild in &mut self.guilds {
            let members = guild.members.iter_mut().chain(
                guild
                    .voice_states
                    .iter_mut()
                    .filter_map(|state| state.member.as_deref_mut()),
            );
            for member in members {
                member
                    .user
                    .resolve(|id| by_id.get(&id).map(|user| (*user).clone()));
            }
        }
    }
}
