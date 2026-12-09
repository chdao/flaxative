//! Member cosmetics (member cosmetics plan, Task 18; spec §5): the banner behind a member-list
//! row ("nameplate") and the font of a member's name, as the fork's `feature/member-cosmetics`
//! serves them (`fluxer_api/src/api/cosmetics/{CosmeticsController,CosmeticsService,
//! WearCheck}.ts`, `fluxer_docs/.../http-api/member-cosmetics.mdx`).
//!
//! A scenario's `[cosmetics]` table says what the server is:
//!
//! - `advertised = true`: `features.member_cosmetics: true` in the discovery document,
//!   `member_cosmetics` in READY's `gateway_features`, the routes and media paths below served,
//!   and members carry their `cosmetics` key. Without it (or without the table) the server is
//!   upstream's: no key anywhere, every cosmetics route and media path a 404 `NOT_FOUND` as any
//!   unknown route, and no member carries the key, even one a fixture gave it.
//! - The routes (all behind the session's token): `GET /cosmetics/catalogue`,
//!   `GET|POST /guilds/{g}/nameplates`, `PATCH|DELETE /guilds/{g}/nameplates/{id}`,
//!   `PUT /guilds/{g}/members/@me/cosmetics`, `PUT /users/@me/cosmetics/everywhere` (202),
//!   `DELETE /guilds/{g}/members/{u}/cosmetics` (204), `GET|PUT /guilds/{g}/nameplate-blocklist`.
//!   The wear check is the server's, step by step and with its errors: an unknown or
//!   unavailable banner, and a community banner of a community the user is not a member of,
//!   are `404 UNKNOWN_NAMEPLATE` alike; a banner the target community blocks is
//!   `403 NAMEPLATE_BLOCKED_IN_GUILD`; an unknown font `404 UNKNOWN_COSMETIC_FONT`. Every
//!   account may wear cosmetics (`feature_member_cosmetics` is 1).
//! - Media, without a token as on the media proxy: `nameplates/{id}/{hash}.webp` (a still
//!   WebP; an `a_` hash with `animated=true`, or without the parameter, the animation) drawn by
//!   [`nameplate_frames`](crate::images::nameplate_frames), and
//!   `cosmetic-fonts/{id}/{asset}.{ttf|otf}` (the scenario's font file, verbatim, `font/ttf` or
//!   `font/otf`, `nosniff`, immutable) for a font of the catalogue.
//! - Every change of what a member wears is a `GUILD_MEMBER_UPDATE`; every change of a
//!   community's banner list a `GUILD_NAMEPLATES_UPDATE` with the full list. The member lists
//!   carry the key from then on, and the user's own member in a later READY too.
//! - A member in voice carries the key in `READY`'s voice states too, as the real gateway
//!   embeds the member it holds; and every change of what a member wears is followed by the
//!   member list update of each session subscribed to that guild's list, as the real gateway
//!   follows every `GUILD_MEMBER_UPDATE` (`guild_dispatch_member_list.erl`).
//! - When the user leaves a community (`DELETE /users/@me/guilds/{g}`), every banner of that
//!   community they wear elsewhere comes off (the fork's `source_left` clearing job).
//! - Preset name banners (`preset_banners`, preset banners spec §7.3): `preset` on both wear
//!   routes, at most one of a flag and a preset per member (the fork's row builder), the reset's
//!   banner part taking it off, `preset` / `preset_displayed` on the GET, and the standing
//!   choice of flag and preset that "everywhere" writes and a join by invite wears.
//!
//! Simplifications: an upload's picture is not converted (the media path draws the banner as
//! for any other id) and an upload animates only when it is a GIF; deletes, blocks and the
//! "everywhere" choice, and the clearing after a leave, are applied at once instead of by a
//! background job; no rate limits.
//! The user's own cosmetics in a community that arrives by a timeline `GUILD_CREATE` are not
//! in that dispatch on a later session (it is the fixture's).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::{Path as UrlPath, State};
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE, X_CONTENT_TYPE_OPTIONS};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, patch, put};
use axum::{Json, Router};
use fluxer_proto::gateway::GATEWAY_FEATURE_MEMBER_COSMETICS;
use fluxer_proto::models::{
    AssetHash, CatalogueLimits, CosmeticFont, CosmeticsCatalogue, FlagCode, FontFormat,
    GuildNameplatesUpdate, MemberCosmetics, NAMEPLATE_NAME_MAX, NAMEPLATE_NAME_MIN, NameFontRef,
    Nameplate, NameplateBlocklist, NameplateRef, Patch, PresetCode, ResetCosmetics, SetCosmetics,
    UserPartial,
};
use fluxer_proto::{Permissions, Snowflake};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::Error;
use crate::chat::{Refused, snowflake};
use crate::http::{authorize_persona, refused};
use crate::permissions;
use crate::scenario::{Mutable, World, read_json, typed};

/// The discovery feature of member cosmetics (`features.member_cosmetics`).
pub(crate) const MEMBER_COSMETICS: &str = "member_cosmetics";
/// The most banners on a community's blocklist (`MAX_NAMEPLATE_BLOCKLIST`).
const MAX_BLOCKLIST: usize = NameplateBlocklist::MAX_IDS;
/// The smallest banner source the server takes (spec §5.2): 320×64.
const MIN_SOURCE: (u32, u32) = (320, 64);
/// Ids handed to banners uploaded while the server runs.
const FIRST_UPLOAD_ID: u64 = 1_569_000_000_000_000_001;
/// Ids of the generated members of `[cosmetics.generate]` (`+ 1`, `+ 2`, …).
const GENERATED_USER_BASE: u64 = 1_557_000_000_000_000_000;
/// Ids of the generated banners of `[cosmetics.generate]`.
const GENERATED_BANNER_BASE: u64 = 1_561_000_000_000_000_000;

/// `[cosmetics]` of a scenario.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CosmeticsConfig {
    /// The server has member cosmetics and says so (discovery and READY).
    #[serde(default)]
    advertised: bool,
    /// The instance catalogue: a file under `fixtures/` shaped as `CosmeticsCatalogueResponse`.
    #[serde(default)]
    catalogue: Option<String>,
    /// Community banners: a file under `fixtures/` holding `[{guild_id, nameplates}]` (each a
    /// `NameplateResponse` with its uploader `user`; `worn_by` is counted by the server). A
    /// community the user is not in may own banners too.
    #[serde(default)]
    guild_nameplates: Option<String>,
    /// Members added to a guild of READY: a file under `fixtures/` holding `{guild_id, users,
    /// members, presences}` (full users, READY-shaped members, the online ones' presences).
    #[serde(default)]
    members: Option<String>,
    /// What members wear when the server starts: a file under `fixtures/` holding
    /// `[{guild_id, user_id, nameplate_id?, name_font_id?}]`.
    #[serde(default)]
    wearing: Option<String>,
    /// The communities' blocklists: a file under `fixtures/` holding `{guild_id: [ids]}`.
    #[serde(default)]
    blocklists: Option<String>,
    /// The file of each font of the catalogue, by font id: a path under `fixtures/`.
    #[serde(default)]
    font_files: BTreeMap<Snowflake, String>,
    /// Members and instance banners drawn in code (`cosmetics_large`).
    #[serde(default)]
    generate: Option<GenerateConfig>,
    /// Scripted steps (`[[cosmetics.step]]`).
    #[serde(default, rename = "step")]
    steps: Vec<StepConfig>,
    /// Members' own banners (`[cosmetics.personal]`, `personal_nameplates.rs`).
    #[serde(default)]
    personal: Option<crate::personal_nameplates::PersonalConfig>,
    /// The server has flag banners and says so (flag banners, #1528): `features.flag_banners`,
    /// `flag_banners` in READY, the `flag` of the wear routes and the reset, bit 2 of
    /// `nameplate_flags` with `nameplate_flags_mask` (needs `[cosmetics.personal]` for the
    /// guild objects' `nameplate_flags`).
    #[serde(default)]
    flag_banners: bool,
    /// The server has preset name banners and says so (preset banners spec §7.3):
    /// `features.preset_banners`, `preset_banners` in READY, the `preset` of the wear routes
    /// (one of a flag and a preset, spec §4.3), `nameplate: true` and `{}` taking it off, and
    /// `preset` / `preset_displayed` on `GET …/members/@me/cosmetics`.
    #[serde(default)]
    preset_banners: bool,
    /// Users for whom preset banners are off (the fork's `feature_preset_banners` at 0 in a
    /// rule that matches only them): their saves with a preset answer `MISSING_PERMISSIONS`
    /// (clearing still works) and their payloads carry none.
    #[serde(default)]
    preset_banners_off_for: BTreeSet<Snowflake>,
}

/// The flag codes the fork takes (`FlagBannerCodeType`): the client's list, the same 253.
fn known_flag(code: &FlagCode) -> bool {
    include_str!("../../flaxative-ui/assets/flags/names.tsv")
        .lines()
        .filter(|line| !line.starts_with('#'))
        .any(|line| line.split('\t').next() == Some(code.as_str()))
}

/// The preset banner codes the fork takes (`PRESET_BANNER_CODES`): its `codes.json`, vendored.
pub(crate) fn known_preset(code: &PresetCode) -> bool {
    serde_json::from_str::<Vec<String>>(include_str!(
        "../../../fixtures/cosmetics/presets/codes.json"
    ))
    .is_ok_and(|codes| codes.iter().any(|known| known == code.as_str()))
}

/// The `preset_banners` capability's name, in discovery and READY.
pub(crate) const PRESET_BANNERS: &str = fluxer_proto::gateway::GATEWAY_FEATURE_PRESET_BANNERS;

/// `HIDE_FLAG_BANNERS`, bit 2 of a guild's `nameplate_flags`.
pub(crate) const HIDE_FLAGS: u32 = 4;
/// The `flag_banners` capability's name, in discovery and READY.
pub(crate) const FLAG_BANNERS: &str = "flag_banners";

/// `[cosmetics.generate]`: the guild gets members up to `members` in all, and `banners`
/// instance banners, each worn by one of the generated members.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct GenerateConfig {
    guild_id: Snowflake,
    members: u32,
    banners: u32,
}

/// `[[cosmetics.step]]`: something that changes on the server while the client runs. Played
/// by name from a test (`DevServer::cosmetics_script().trigger(name)`), or `after_ms` after
/// the server's first READY.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct StepConfig {
    name: String,
    #[serde(default)]
    after_ms: Option<u64>,
    kind: StepKind,
    /// The community of a `nameplates_update`.
    #[serde(default)]
    guild_id: Option<Snowflake>,
    /// Banners added to (or replacing those with the same id in) the community's list: a file
    /// under `fixtures/` holding a `NameplateResponse` list.
    #[serde(default)]
    add: Option<String>,
    /// Banners deleted from the list (taken off their wearers).
    #[serde(default)]
    remove: Vec<Snowflake>,
    /// The owner, slot and new picture of a `personal_replace`.
    #[serde(default)]
    user_id: Option<Snowflake>,
    #[serde(default)]
    slot: Option<u8>,
    #[serde(default)]
    asset: Option<AssetHash>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum StepKind {
    /// Another member changes the community's banners: `GUILD_NAMEPLATES_UPDATE`.
    NameplatesUpdate,
    /// A member replaces the picture of their own banner in a slot: a `GUILD_MEMBER_UPDATE`
    /// in each community where it shows (personal name banners).
    PersonalReplace,
}

/// A step, ready to play.
#[derive(Clone, Debug)]
enum Step {
    Nameplates {
        name: String,
        after: Option<Duration>,
        guild: Snowflake,
        add: Vec<Nameplate>,
        remove: Vec<Snowflake>,
    },
    PersonalReplace {
        name: String,
        after: Option<Duration>,
        user: Snowflake,
        slot: u8,
        asset: AssetHash,
    },
}

impl Step {
    fn name(&self) -> &str {
        match self {
            Self::Nameplates { name, .. } | Self::PersonalReplace { name, .. } => name,
        }
    }

    fn after(&self) -> Option<Duration> {
        match self {
            Self::Nameplates { after, .. } | Self::PersonalReplace { after, .. } => *after,
        }
    }
}

/// Why a cosmetics step could not be played.
#[derive(Debug, thiserror::Error)]
pub enum CosmeticsScriptError {
    /// The scenario has no `[[cosmetics.step]]` of that name.
    #[error("the scenario has no cosmetics step called {0:?}")]
    UnknownStep(String),
    /// The scenario's server does not have member cosmetics.
    #[error("the scenario's server does not have member cosmetics")]
    NotAdvertised,
}

/// `{guild_id, nameplates}` of the community banners file.
#[derive(Deserialize)]
struct GuildBanners {
    guild_id: Snowflake,
    nameplates: Vec<Nameplate>,
}

/// One entry of the wearing file.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Wearing {
    guild_id: Snowflake,
    user_id: Snowflake,
    #[serde(default)]
    nameplate_id: Option<Snowflake>,
    #[serde(default)]
    name_font_id: Option<Snowflake>,
    /// The member's own banner (personal name banners): one of their slots'.
    #[serde(default)]
    personal_nameplate_id: Option<Snowflake>,
    /// The member's flag (flag banners).
    #[serde(default)]
    flag: Option<FlagCode>,
    /// The member's preset banner: stored as written, a code no client draws included (the
    /// wear routes refuse one; a newer server's list might hold it).
    #[serde(default)]
    preset: Option<PresetCode>,
}

/// A font of the catalogue and its file.
#[derive(Debug)]
struct FontFile {
    asset: AssetHash,
    format: FontFormat,
    bytes: Vec<u8>,
}

/// What does not change while the server runs.
#[derive(Debug, Default)]
pub(crate) struct Cosmetics {
    advertised: bool,
    fonts: HashMap<Snowflake, FontFile>,
    steps: Vec<Step>,
    /// The guilds the user is in, `READY`-shaped with every member (as loaded, before the
    /// members are stripped), for the membership and permission checks of guilds that
    /// administration does not hold (a timeline `GUILD_CREATE`'s).
    guilds: HashMap<Snowflake, Value>,
    timeline_started: AtomicBool,
    /// The server has members' own banners and says so (`[cosmetics.personal]`).
    personal: bool,
    /// The server has flag banners and says so (`flag_banners`).
    flags: bool,
    /// The server has preset banners and says so (`preset_banners`).
    presets: bool,
}

/// What changes while the server runs (in [`Mutable`]).
#[derive(Debug, Default)]
pub(crate) struct CosmeticsState {
    /// Instance banners, in catalogue order.
    instance: Vec<Nameplate>,
    fonts: Vec<CosmeticFont>,
    limits: CatalogueLimits,
    /// Each community's banners, oldest first; `worn_by` is counted when listed.
    guilds: BTreeMap<Snowflake, Vec<Nameplate>>,
    blocklists: HashMap<Snowflake, BTreeSet<Snowflake>>,
    /// What each member chose, by guild and user (the community slot and the font; members
    /// choosing nothing are absent). What members see is [`shown`](Self::shown).
    pub(crate) worn: BTreeMap<(Snowflake, Snowflake), MemberCosmetics>,
    /// What each member's payloads carry now, by guild and user: [`worn`](Self::worn) with
    /// the member's own banner in place of the community slot where it shows (personal name
    /// banners spec §5.5). Absent for nothing.
    pub(crate) shown: BTreeMap<(Snowflake, Snowflake), MemberCosmetics>,
    /// Uploads so far.
    uploads: u64,
    /// Members' own banners.
    pub(crate) personal: crate::personal_nameplates::PersonalBanners,
    /// The server has flag banners: a member's flag shows where the community does not hide
    /// them.
    pub(crate) flag_banners: bool,
    /// The server has preset banners: a member's preset shows unless they are off for them.
    pub(crate) preset_banners: bool,
    /// Users for whom preset banners are off.
    preset_off: BTreeSet<Snowflake>,
    /// Each user's standing choice of flag and preset (the fork's `user_cosmetics_defaults`,
    /// #1541, for these two fields only): written by "everywhere", worn in a community the
    /// user joins later where they wear neither.
    standing: BTreeMap<Snowflake, Standing>,
}

/// The flag and preset parts of a user's standing choice: at most one is set.
#[derive(Clone, Copy, Debug, Default)]
struct Standing {
    flag: Option<FlagCode>,
    preset: Option<PresetCode>,
}

impl CosmeticsState {
    /// A banner anyone may know of by id: an instance banner, or a community's.
    fn nameplate(&self, id: Snowflake) -> Option<&Nameplate> {
        self.instance
            .iter()
            .chain(self.guilds.values().flatten())
            .find(|nameplate| nameplate.id == id)
    }

    /// Whether `guild`'s blocklist holds `id`.
    pub(crate) fn blocks(&self, guild: Snowflake, id: Snowflake) -> bool {
        self.blocklists
            .get(&guild)
            .is_some_and(|blocked| blocked.contains(&id))
    }

    /// What `user`'s payloads in `guild` carry, with the community's `flags`: the choice,
    /// with their own banner in place of the community slot where it shows.
    pub(crate) fn resolve_shown(
        &self,
        flags: u32,
        guild: Snowflake,
        user: Snowflake,
    ) -> Option<MemberCosmetics> {
        let mut shown = self.worn.get(&(guild, user)).cloned().unwrap_or_default();
        // A flag shows where the community does not hide them (`HIDE_FLAGS`, bit 2).
        if !self.flag_banners || flags & HIDE_FLAGS != 0 {
            shown.flag = None;
        }
        // A preset shows where preset banners are on for its wearer, and never next to a shown
        // flag (the fork's payload: a row a mixed-version rollout left with both sends the
        // flag only).
        if !self.may_wear_preset(user) || shown.flag.is_some() {
            shown.preset = None;
        }
        if let Some(plate) = self
            .personal
            .shown_ref(flags, guild, user, |id| self.blocks(guild, id))
        {
            shown.nameplate = Some(plate);
        }
        (!shown.is_empty()).then_some(shown)
    }

    /// Whether preset banners are on for `user` (`userMayWearPresetBanner`).
    pub(crate) fn may_wear_preset(&self, user: Snowflake) -> bool {
        self.preset_banners && !self.preset_off.contains(&user)
    }

    /// The upload limit of banners, in bytes.
    pub(crate) fn upload_max_bytes(&self) -> u64 {
        self.limits.upload_max_bytes
    }

    fn worn_by(&self, id: Snowflake) -> u32 {
        let count = self
            .worn
            .values()
            .filter(|worn| worn.nameplate.as_ref().is_some_and(|plate| plate.id == id))
            .count();
        u32::try_from(count).unwrap_or(u32::MAX)
    }

    /// A community's list as its members get it: each banner with its uploader and wearer
    /// count.
    fn guild_list(&self, guild: Snowflake) -> Vec<Nameplate> {
        self.guilds
            .get(&guild)
            .into_iter()
            .flatten()
            .map(|nameplate| Nameplate {
                worn_by: Some(self.worn_by(nameplate.id)),
                ..nameplate.clone()
            })
            .collect()
    }

    fn catalogue(&self) -> CosmeticsCatalogue {
        CosmeticsCatalogue {
            nameplates: self
                .instance
                .iter()
                .map(|nameplate| Nameplate {
                    user: None,
                    worn_by: None,
                    ..nameplate.clone()
                })
                .collect(),
            fonts: self.fonts.clone(),
            limits: self.limits,
            // No personal presets here: the devserver assigns none.
            personal_presets: Vec::new(),
        }
    }

    fn font(&self, id: Snowflake) -> Option<&CosmeticFont> {
        self.fonts.iter().find(|font| font.id == id)
    }
}

/// What [`load`] gives the world.
pub(crate) struct Loaded {
    pub(crate) cosmetics: Cosmetics,
    pub(crate) state: CosmeticsState,
}

/// Reads `[cosmetics]` and prepares `READY` (before it is checked against the protocol
/// types): the added and generated members join their guild, and, on a server that has
/// cosmetics, each member wearing something carries its `cosmetics` key. On a server without,
/// no member of `READY` carries the key.
pub(crate) fn load(
    fixtures_dir: &Path,
    scenario_path: &Path,
    config: Option<&CosmeticsConfig>,
    ready: &mut Value,
) -> Result<Loaded, Error> {
    let config = config.cloned().unwrap_or_default();
    let invalid = |reason: String| Error::Fixture {
        path: scenario_path.to_owned(),
        reason,
    };
    let mut state = CosmeticsState::default();
    if let Some(name) = &config.catalogue {
        let path = fixtures_dir.join(name);
        let catalogue: CosmeticsCatalogue = typed(&path, &read_json(&path)?)?;
        state.instance = catalogue.nameplates;
        state.fonts = catalogue.fonts;
        state.limits = catalogue.limits;
    }
    if let Some(name) = &config.guild_nameplates {
        let path = fixtures_dir.join(name);
        let lists: Vec<GuildBanners> = typed(&path, &read_json(&path)?)?;
        for list in lists {
            state.guilds.insert(list.guild_id, list.nameplates);
        }
    }
    if let Some(name) = &config.blocklists {
        let path = fixtures_dir.join(name);
        let lists: BTreeMap<Snowflake, Vec<Snowflake>> = typed(&path, &read_json(&path)?)?;
        state.blocklists = lists
            .into_iter()
            .map(|(guild, ids)| (guild, ids.into_iter().collect()))
            .collect();
    }
    if let Some(name) = &config.members {
        add_members(&fixtures_dir.join(name), ready)?;
    }
    let mut wearing: Vec<Wearing> = match &config.wearing {
        Some(name) => {
            let path = fixtures_dir.join(name);
            typed(&path, &read_json(&path)?)?
        }
        None => Vec::new(),
    };
    if let Some(generate) = &config.generate {
        generate_large(generate, &mut state, &mut wearing, ready).map_err(invalid)?;
    }
    let mut fonts = HashMap::new();
    for (id, name) in &config.font_files {
        let font = state
            .font(*id)
            .ok_or_else(|| invalid(format!("font {id} of `font_files` is not in the catalogue")))?;
        let path = fixtures_dir.join(name);
        let bytes = std::fs::read(&path).map_err(|source| Error::Read {
            path: path.clone(),
            source,
        })?;
        fonts.insert(
            *id,
            FontFile {
                asset: font.asset.clone(),
                format: font.format,
                bytes,
            },
        );
    }
    state.flag_banners = config.flag_banners;
    state.preset_banners = config.preset_banners;
    state.preset_off = config.preset_banners_off_for.clone();
    let personal_config = config.personal.clone().unwrap_or_default();
    state.personal =
        crate::personal_nameplates::PersonalBanners::load(&personal_config).map_err(&invalid)?;
    let mut steps = Vec::with_capacity(config.steps.len());
    for step in &config.steps {
        let after = step.after_ms.map(Duration::from_millis);
        match step.kind {
            StepKind::NameplatesUpdate => {
                let add = match &step.add {
                    Some(name) => {
                        let path = fixtures_dir.join(name);
                        typed(&path, &read_json(&path)?)?
                    }
                    None => Vec::new(),
                };
                let guild = step
                    .guild_id
                    .ok_or_else(|| invalid(format!("step {:?} names no `guild_id`", step.name)))?;
                steps.push(Step::Nameplates {
                    name: step.name.clone(),
                    after,
                    guild,
                    add,
                    remove: step.remove.clone(),
                });
            }
            StepKind::PersonalReplace => {
                let (Some(user), Some(slot), Some(asset)) =
                    (step.user_id, step.slot, step.asset.clone())
                else {
                    return Err(invalid(format!(
                        "step {:?} needs `user_id`, `slot` and `asset`",
                        step.name
                    )));
                };
                steps.push(Step::PersonalReplace {
                    name: step.name.clone(),
                    after,
                    user,
                    slot,
                    asset,
                });
            }
        }
    }

    let mut guilds = HashMap::new();
    for guild in ready["guilds"].as_array_mut().into_iter().flatten() {
        let Some(id) = snowflake(&guild["id"]) else {
            continue;
        };
        // `get_mut`: indexing would add `"members": null` to an unavailable guild.
        let members = guild.get_mut("members").and_then(Value::as_array_mut);
        for member in members.into_iter().flatten() {
            if let Some(fields) = member.as_object_mut() {
                // Upstream has no key; the server with cosmetics writes it from its own state.
                fields.remove("cosmetics");
            }
        }
        let flags = personal_config.flags(id);
        if state.personal.advertised() && guild["properties"].is_object() {
            // Always sent, 0 included (the fork's guild object).
            guild["properties"]["nameplate_flags"] = json!(flags);
        }
        if config.advertised {
            for entry in wearing.iter().filter(|entry| entry.guild_id == id) {
                let worn = resolve(&state, entry).map_err(&invalid)?;
                if let Some(personal) = entry.personal_nameplate_id {
                    state
                        .personal
                        .wear_at_load(id, entry.user_id, personal)
                        .map_err(&invalid)?;
                }
                let Some(member) = guild
                    .get_mut("members")
                    .and_then(Value::as_array_mut)
                    .into_iter()
                    .flatten()
                    .find(|member| snowflake(&member["user"]["id"]) == Some(entry.user_id))
                else {
                    return Err(invalid(format!(
                        "user {} wears something in guild {id} but is not a member of it",
                        entry.user_id
                    )));
                };
                state.worn.insert((id, entry.user_id), worn);
                match state.resolve_shown(flags, id, entry.user_id) {
                    Some(shown) => {
                        member["cosmetics"] = json!(shown);
                        state.shown.insert((id, entry.user_id), shown);
                    }
                    None => {
                        if let Some(fields) = member.as_object_mut() {
                            fields.remove("cosmetics");
                        }
                    }
                }
            }
        }
        if guild["properties"].is_object() {
            guilds.insert(id, guild.clone());
        }
    }
    if config.advertised
        && let Some(entry) = wearing
            .iter()
            .find(|entry| !guilds.contains_key(&entry.guild_id))
    {
        return Err(invalid(format!(
            "guild {} of the wearing file is not an available guild of READY",
            entry.guild_id
        )));
    }
    Ok(Loaded {
        cosmetics: Cosmetics {
            advertised: config.advertised,
            fonts,
            steps,
            guilds,
            timeline_started: AtomicBool::new(false),
            personal: state.personal.advertised(),
            flags: config.flag_banners,
            presets: config.preset_banners,
        },
        state,
    })
}

/// What a wearing entry wears, as the member key carries it.
fn resolve(state: &CosmeticsState, entry: &Wearing) -> Result<MemberCosmetics, String> {
    let nameplate = match entry.nameplate_id {
        Some(id) => {
            let nameplate = state
                .nameplate(id)
                .ok_or_else(|| format!("banner {id} of the wearing file is unknown"))?;
            Some(nameplate_ref(nameplate))
        }
        None => None,
    };
    let name_font = match entry.name_font_id {
        Some(id) => {
            let font = state
                .font(id)
                .ok_or_else(|| format!("font {id} of the wearing file is unknown"))?;
            Some(font_ref(font))
        }
        None => None,
    };
    Ok(MemberCosmetics {
        nameplate,
        name_font,
        flag: entry.flag,
        preset: entry.preset,
    })
}

fn nameplate_ref(nameplate: &Nameplate) -> NameplateRef {
    NameplateRef {
        id: nameplate.id,
        asset: nameplate.asset.clone(),
        personal: false,
    }
}

fn font_ref(font: &CosmeticFont) -> NameFontRef {
    NameFontRef {
        id: font.id,
        asset: font.asset.clone(),
        format: font.format,
        family: font.family.clone(),
    }
}

/// The members file: its users join `READY.users` (those it lacks), its members and presences
/// the guild's, whose `member_count` follows.
fn add_members(path: &Path, ready: &mut Value) -> Result<(), Error> {
    let file = read_json(path)?;
    let invalid = |reason: String| Error::Fixture {
        path: path.to_owned(),
        reason,
    };
    typed::<Vec<UserPartial>>(path, &file["users"])?;
    typed::<Vec<fluxer_proto::GuildMember>>(path, &file["members"])?;
    let guild = snowflake(&file["guild_id"]).ok_or_else(|| invalid("no `guild_id`".into()))?;
    let list = |key: &str| file[key].as_array().cloned().unwrap_or_default();
    join_guild(
        ready,
        guild,
        list("users"),
        list("members"),
        list("presences"),
    )
    .map_err(invalid)
}

/// Adds users, members and presences to a guild of `READY`.
pub(crate) fn join_guild(
    ready: &mut Value,
    guild: Snowflake,
    users: Vec<Value>,
    members: Vec<Value>,
    presences: Vec<Value>,
) -> Result<(), String> {
    if !ready["users"].is_array() {
        ready["users"] = json!([]);
    }
    let known: BTreeSet<String> = ready["users"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|user| user["id"].as_str().map(str::to_owned))
        .collect();
    if let Some(list) = ready["users"].as_array_mut() {
        list.extend(
            users
                .into_iter()
                .filter(|user| user["id"].as_str().is_some_and(|id| !known.contains(id))),
        );
    }
    let target = ready["guilds"]
        .as_array_mut()
        .into_iter()
        .flatten()
        .find(|known| snowflake(&known["id"]) == Some(guild))
        .ok_or_else(|| format!("guild {guild} is not in READY"))?;
    for (key, items) in [("members", members), ("presences", presences)] {
        match target[key].as_array_mut() {
            Some(list) => list.extend(items),
            None => target[key] = Value::Array(items),
        }
    }
    let count = target["members"].as_array().map_or(0, Vec::len);
    target["member_count"] = json!(count);
    Ok(())
}

/// `[cosmetics.generate]`: members `member0001`, … (every third online) until the guild has
/// `members`, and `banners` instance banners `Banner 001`, … (every twentieth animated), the
/// n-th worn by the n-th generated member.
fn generate_large(
    config: &GenerateConfig,
    state: &mut CosmeticsState,
    wearing: &mut Vec<Wearing>,
    ready: &mut Value,
) -> Result<(), String> {
    let existing = ready["guilds"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|guild| snowflake(&guild["id"]) == Some(config.guild_id))
        .and_then(|guild| guild["members"].as_array())
        .map_or(0, Vec::len);
    let wanted = usize::try_from(config.members).unwrap_or(usize::MAX);
    let count = wanted.saturating_sub(existing);
    if usize::try_from(config.banners).unwrap_or(usize::MAX) > count {
        return Err(format!(
            "{} generated banners need as many generated members, not {count}",
            config.banners
        ));
    }
    let mut users = Vec::with_capacity(count);
    let mut members = Vec::with_capacity(count);
    let mut presences = Vec::new();
    for n in 1..=count {
        let id = Snowflake(GENERATED_USER_BASE + u64::try_from(n).unwrap_or(0));
        let user = json!({
            "id": id,
            "username": format!("member{n:04}"),
            "discriminator": "0000",
            "global_name": format!("Member {n:04}"),
            "avatar": null,
            "avatar_color": null,
            "bot": false,
            "system": false,
            "flags": 0,
        });
        members.push(json!({
            "user": user,
            "roles": [],
            "joined_at": "2026-10-02T18:04:11.000Z",
            "mute": false,
            "deaf": false,
        }));
        if n % 3 == 0 {
            presences.push(json!({
                "user": user,
                "status": "online",
                "afk": false,
                "mobile": false,
                "custom_status": null,
                "guild_id": config.guild_id,
            }));
        }
        users.push(user);
    }
    for n in 1..=config.banners {
        let id = Snowflake(GENERATED_BANNER_BASE + u64::from(n));
        let animated = n % 20 == 0;
        let digest = format!("{:08x}", 0x5eed_0000 + n);
        let asset = if animated {
            format!("a_{digest}")
        } else {
            digest
        };
        state.instance.push(Nameplate {
            id,
            guild_id: None,
            name: format!("Banner {n:03}"),
            asset: AssetHash::new(&asset).ok_or("a generated hash is not a hash")?,
            animated,
            user: None,
            worn_by: None,
        });
        wearing.push(Wearing {
            guild_id: config.guild_id,
            user_id: Snowflake(GENERATED_USER_BASE + u64::from(n)),
            nameplate_id: Some(id),
            name_font_id: None,
            personal_nameplate_id: None,
            flag: None,
            preset: None,
        });
    }
    join_guild(ready, config.guild_id, users, members, presences)
}

impl Cosmetics {
    /// Whether the server has member cosmetics: says so, serves the routes and media paths.
    pub(crate) fn advertised(&self) -> bool {
        self.advertised
    }

    /// Whether the server has members' own banners and says so.
    pub(crate) fn personal_advertised(&self) -> bool {
        self.personal
    }

    /// Whether the server has flag banners and says so.
    pub(crate) fn flags_advertised(&self) -> bool {
        self.flags
    }

    /// Whether the server has preset banners and says so.
    pub(crate) fn presets_advertised(&self) -> bool {
        self.presets
    }

    /// Takes in a timeline `GUILD_CREATE` (before its members are stripped): a guild the
    /// permission checks can read. On a server with members' own banners its guild object
    /// carries `nameplate_flags` (0), as every guild object then does.
    pub(crate) fn guild_created(&mut self, guild: &mut Value) {
        if let Some(id) = snowflake(&guild["id"])
            && guild["properties"].is_object()
        {
            if self.personal && guild["properties"].get("nameplate_flags").is_none() {
                guild["properties"]["nameplate_flags"] = json!(0);
            }
            self.guilds.insert(id, guild.clone());
        }
    }
}

/// Says what the server is: `features.member_cosmetics` in the discovery document and
/// `member_cosmetics` in READY's `gateway_features` when it has cosmetics; neither otherwise.
pub(crate) fn announce(advertised: bool, well_known: &mut Value, ready: &mut Value) {
    if !advertised {
        return;
    }
    well_known["features"][MEMBER_COSMETICS] = json!(true);
    announce_in_ready(advertised, ready);
}

/// [`announce`] for members' own banners: `features.personal_nameplates` and
/// `personal_nameplates` in READY's `gateway_features`, only on a server that has them.
pub(crate) fn announce_personal(advertised: bool, well_known: &mut Value, ready: &mut Value) {
    if !advertised {
        return;
    }
    well_known["features"][crate::personal_nameplates::PERSONAL_NAMEPLATES] = json!(true);
    announce_personal_in_ready(advertised, ready);
}

/// [`announce`] for flag banners: `features.flag_banners` and `flag_banners` in READY's
/// `gateway_features`, only on a server that has them.
pub(crate) fn announce_flags(advertised: bool, well_known: &mut Value, ready: &mut Value) {
    if !advertised {
        return;
    }
    well_known["features"][FLAG_BANNERS] = json!(true);
    announce_flags_in_ready(advertised, ready);
}

/// The `READY` half of [`announce_flags`].
pub(crate) fn announce_flags_in_ready(advertised: bool, ready: &mut Value) {
    if !advertised {
        return;
    }
    let Some(ready) = ready.as_object_mut() else {
        return;
    };
    let mut features: Vec<Value> = ready
        .get("gateway_features")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if !features.iter().any(|known| known == FLAG_BANNERS) {
        features.push(json!(FLAG_BANNERS));
    }
    ready.insert("gateway_features".to_owned(), Value::Array(features));
}

/// [`announce`] for preset banners: `features.preset_banners` and `preset_banners` in READY's
/// `gateway_features`, only on a server that has them.
pub(crate) fn announce_presets(advertised: bool, well_known: &mut Value, ready: &mut Value) {
    if !advertised {
        return;
    }
    well_known["features"][PRESET_BANNERS] = json!(true);
    announce_presets_in_ready(advertised, ready);
}

/// The `READY` half of [`announce_presets`].
pub(crate) fn announce_presets_in_ready(advertised: bool, ready: &mut Value) {
    if !advertised {
        return;
    }
    let Some(ready) = ready.as_object_mut() else {
        return;
    };
    let mut features: Vec<Value> = ready
        .get("gateway_features")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if !features.iter().any(|known| known == PRESET_BANNERS) {
        features.push(json!(PRESET_BANNERS));
    }
    ready.insert("gateway_features".to_owned(), Value::Array(features));
}

/// The `READY` half of [`announce_personal`], for every persona's `READY`.
pub(crate) fn announce_personal_in_ready(advertised: bool, ready: &mut Value) {
    if !advertised {
        return;
    }
    let Some(ready) = ready.as_object_mut() else {
        return;
    };
    let feature = fluxer_proto::gateway::GATEWAY_FEATURE_PERSONAL_NAMEPLATES;
    let mut features: Vec<Value> = ready
        .get("gateway_features")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if !features.iter().any(|known| known == feature) {
        features.push(json!(feature));
    }
    ready.insert("gateway_features".to_owned(), Value::Array(features));
}

/// The `READY` half of [`announce`]: `member_cosmetics` in its `gateway_features` when the
/// server has cosmetics. Every persona's `READY` carries it, as the real server says it in
/// every session's (member cosmetics plan, Task 34).
pub(crate) fn announce_in_ready(advertised: bool, ready: &mut Value) {
    if !advertised {
        return;
    }
    let Some(ready) = ready.as_object_mut() else {
        return;
    };
    let mut features: Vec<Value> = ready
        .get("gateway_features")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if !features
        .iter()
        .any(|feature| feature == GATEWAY_FEATURE_MEMBER_COSMETICS)
    {
        features.push(json!(GATEWAY_FEATURE_MEMBER_COSMETICS));
    }
    ready.insert("gateway_features".to_owned(), Value::Array(features));
}

fn unknown_nameplate() -> Refused {
    Refused::new(404, "UNKNOWN_NAMEPLATE", "Unknown name banner.")
}

fn unknown_font() -> Refused {
    Refused::new(404, "UNKNOWN_COSMETIC_FONT", "Unknown name font.")
}

fn blocked() -> Refused {
    Refused::new(
        403,
        "NAMEPLATE_BLOCKED_IN_GUILD",
        "This name banner is blocked in this community.",
    )
}

fn unknown_guild() -> Refused {
    Refused::new(404, "UNKNOWN_GUILD", "Community wasn't found.")
}

fn unknown_member() -> Refused {
    Refused::new(
        404,
        "UNKNOWN_MEMBER",
        "Member wasn't found in this community.",
    )
}

fn missing_permissions() -> Refused {
    Refused::new(
        403,
        "MISSING_PERMISSIONS",
        "You don't have the permissions required to perform this action.",
    )
}

/// `INVALID_FORM_BODY` on `preset`: not a listed code, or beside a flag code.
fn invalid_preset() -> Refused {
    Refused::form("preset", "INVALID_FORMAT")
}

fn invalid_body() -> Refused {
    Refused::new(400, "INVALID_FORM_BODY", "Invalid Form Body")
}

fn max_guild_nameplates(max: u32) -> Refused {
    let noun = if max == 1 {
        "name banner"
    } else {
        "name banners"
    };
    Refused::new(
        400,
        "MAX_GUILD_NAMEPLATES",
        &format!("You've reached the maximum of {max} {noun}."),
    )
}

/// The `image` of a banner upload, as the server takes it: PNG, JPEG, WebP or GIF, at least
/// 320×64, at most `max_bytes`.
pub(crate) fn checked_upload(body: &Value, max_bytes: u64) -> Result<crate::admin::Image, Refused> {
    let image = crate::admin::image("image", &body["image"])?
        .ok_or_else(|| Refused::form("image", "BASE_TYPE_REQUIRED"))?;
    let taken = matches!(
        image.mime.as_str(),
        "image/png" | "image/jpeg" | "image/webp" | "image/gif"
    );
    let large_enough = image
        .size
        .is_some_and(|(width, height)| width >= MIN_SOURCE.0 && height >= MIN_SOURCE.1);
    if !taken || !large_enough {
        return Err(format_refused());
    }
    if u64::try_from(image.bytes.len()).unwrap_or(u64::MAX) > max_bytes {
        return Err(Refused::form_message(
            "image",
            "BASE64_IMAGE_TOO_LARGE",
            "The image is too large.",
        ));
    }
    Ok(image)
}

fn format_refused() -> Refused {
    Refused::form_message(
        "image",
        "INVALID_IMAGE_FORMAT",
        "Invalid image format. Supported extensions: png, jpg, jpeg, gif, webp.",
    )
}

/// A JSON body; an empty one is `{}`.
fn body(bytes: &Bytes) -> Result<Value, Refused> {
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return Ok(json!({}));
    }
    serde_json::from_slice(bytes).map_err(|_| invalid_body())
}

/// A banner name of 2 to 32 characters (`NAMEPLATE_NAME`).
fn banner_name(value: &Value) -> Result<String, Refused> {
    let name = value
        .as_str()
        .ok_or_else(|| Refused::form("name", "BASE_TYPE_REQUIRED"))?
        .trim();
    let count = name.chars().count();
    if !(NAMEPLATE_NAME_MIN..=NAMEPLATE_NAME_MAX).contains(&count) {
        return Err(Refused::form_message(
            "name",
            "BASE_TYPE_BAD_LENGTH",
            &format!("Must be between {NAMEPLATE_NAME_MIN} and {NAMEPLATE_NAME_MAX} in length."),
        ));
    }
    Ok(name.to_owned())
}

impl World {
    /// The guild as the membership and permission checks read it: as administration holds it
    /// now, else as it was loaded.
    fn cosmetics_view(&self, mutable: &Mutable, guild: Snowflake) -> Option<Value> {
        mutable
            .admin
            .view(guild)
            .or_else(|| self.cosmetics.guilds.get(&guild).cloned())
    }

    /// `user` as a partial user: one of `READY`'s users, or the signed-in user.
    fn partial_user(&self, user: Snowflake) -> Option<Value> {
        if user == self.me_id {
            return Some(self.author.clone());
        }
        self.users.get(&user).cloned()
    }

    /// Whether `user` is a member of `guild` now: for the signed-in user, a guild of theirs
    /// they have not left.
    pub(crate) fn cosmetics_member(
        &self,
        mutable: &Mutable,
        guild: Snowflake,
        user: Snowflake,
    ) -> bool {
        if user == self.me_id && self.member_guild(mutable, guild).is_none() {
            return false;
        }
        self.cosmetics_view(mutable, guild)
            .is_some_and(|view| permissions::member(&view, user).is_some())
    }

    /// The guild's view for `user`, who must be a member (`UNKNOWN_GUILD` otherwise, as
    /// `getGuildData` answers).
    fn member_view(
        &self,
        mutable: &Mutable,
        guild: Snowflake,
        user: Snowflake,
    ) -> Result<Value, Refused> {
        if !self.cosmetics_member(mutable, guild, user) {
            return Err(unknown_guild());
        }
        self.cosmetics_view(mutable, guild)
            .ok_or_else(unknown_guild)
    }

    /// The guilds `user` is a member of now, in id order.
    fn cosmetics_guilds_of(&self, mutable: &Mutable, user: Snowflake) -> Vec<Snowflake> {
        let mut guilds: BTreeSet<Snowflake> = self.cosmetics.guilds.keys().copied().collect();
        guilds.extend(mutable.admin.guild_ids());
        guilds
            .into_iter()
            .filter(|guild| self.cosmetics_member(mutable, *guild, user))
            .collect()
    }

    /// `user`'s member of `guild` as answers and events carry it: its full user, and what it
    /// wears now (no key when nothing).
    fn cosmetics_member_json(
        &self,
        mutable: &Mutable,
        guild: Snowflake,
        user: Snowflake,
    ) -> Option<Value> {
        let view = self.cosmetics_view(mutable, guild)?;
        let mut member = permissions::member(&view, user)?.clone();
        if let Some(full) = self.partial_user(user) {
            member["user"] = full;
        }
        let fields = member.as_object_mut()?;
        match mutable.cosmetics.shown.get(&(guild, user)) {
            Some(worn) => {
                fields.insert("cosmetics".to_owned(), json!(worn));
            }
            None => {
                fields.remove("cosmetics");
            }
        }
        Some(member)
    }

    /// `guild`'s `nameplate_flags` as administration holds them now (0 without).
    pub(crate) fn nameplate_flags(&self, mutable: &Mutable, guild: Snowflake) -> u32 {
        self.cosmetics_view(mutable, guild)
            .and_then(|view| view["properties"]["nameplate_flags"].as_u64())
            .and_then(|flags| u32::try_from(flags).ok())
            .unwrap_or(0)
    }

    /// Recomputes what `user`'s payloads in `guild` carry and, when that changed, puts it in
    /// the member lists and the guild as administration holds it. Returns the
    /// `GUILD_MEMBER_UPDATE` to send when something changed.
    pub(crate) fn refresh_shown(
        &self,
        mutable: &mut Mutable,
        guild: Snowflake,
        user: Snowflake,
    ) -> Option<Value> {
        let key = (guild, user);
        let flags = self.nameplate_flags(mutable, guild);
        let after = mutable.cosmetics.resolve_shown(flags, guild, user);
        if mutable.cosmetics.shown.get(&key) == after.as_ref() {
            return None;
        }
        match &after {
            Some(shown) => {
                mutable.cosmetics.shown.insert(key, shown.clone());
            }
            None => {
                mutable.cosmetics.shown.remove(&key);
            }
        }
        self.members.set_cosmetics(guild, user, after.clone());
        self.member_rows.changed(guild, user);
        mutable
            .admin
            .set_member_field(guild, user, "cosmetics", after.map(|shown| json!(shown)));
        let mut event = self.cosmetics_member_json(mutable, guild, user)?;
        event["guild_id"] = json!(guild);
        Some(event)
    }

    /// The members of `guild`'s voice states (of a `READY`) with what they wear, as the real
    /// gateway embeds the member it holds, `cosmetics` and all
    /// (`guild_voice_connection_util.erl` `maybe_attach_member`). Nothing without cosmetics.
    pub(crate) fn wear_in_voice_states(&self, guild: Snowflake, ready_guild: &mut Value) {
        if !self.cosmetics.advertised {
            return;
        }
        let Some(states) = ready_guild
            .get_mut("voice_states")
            .and_then(Value::as_array_mut)
        else {
            return;
        };
        let mutable = self.lock();
        for member in states
            .iter_mut()
            .filter_map(|state| state.get_mut("member"))
            .filter_map(Value::as_object_mut)
        {
            let Some(user) = member.get("user").and_then(|user| snowflake(&user["id"])) else {
                continue;
            };
            match mutable.cosmetics.shown.get(&(guild, user)) {
                Some(worn) => {
                    member.insert("cosmetics".to_owned(), json!(worn));
                }
                None => {
                    member.remove("cosmetics");
                }
            }
        }
    }

    /// Makes `worn` what `user` wears in `guild`: the state, the member lists, the guild as
    /// administration holds it. Returns the `GUILD_MEMBER_UPDATE` to send when something
    /// changed.
    fn wear(
        &self,
        mutable: &mut Mutable,
        guild: Snowflake,
        user: Snowflake,
        worn: MemberCosmetics,
    ) -> Option<Value> {
        let key = (guild, user);
        if worn.is_empty() {
            mutable.cosmetics.worn.remove(&key);
        } else {
            mutable.cosmetics.worn.insert(key, worn);
        }
        self.refresh_shown(mutable, guild, user)
    }

    /// The signed-in user joined `guild`: a new member row, so nothing worn from an earlier
    /// membership there; and their standing flag or preset is worn (the fork's
    /// `wearDefaultOnJoin`, for these two fields; each checked again, so a preset off for them
    /// or no longer listed is left out). Answers the member's `cosmetics` key, for the
    /// `GUILD_CREATE` that announces the membership; dispatches nothing.
    pub(crate) fn cosmetics_joined(
        &self,
        mutable: &mut Mutable,
        guild: Snowflake,
    ) -> Option<Value> {
        let user = self.me_id;
        if !self.cosmetics.advertised {
            return None;
        }
        mutable.cosmetics.personal.take_off(guild, user);
        let standing = mutable
            .cosmetics
            .standing
            .get(&user)
            .copied()
            .unwrap_or_default();
        let worn = MemberCosmetics {
            flag: standing
                .flag
                .filter(|code| self.cosmetics.flags && known_flag(code)),
            preset: standing.preset.filter(|code| {
                self.cosmetics.presets
                    && known_preset(code)
                    && mutable.cosmetics.may_wear_preset(user)
            }),
            ..MemberCosmetics::default()
        };
        self.wear(mutable, guild, user, worn);
        mutable
            .cosmetics
            .shown
            .get(&(guild, user))
            .map(|shown| json!(shown))
    }

    /// Takes banner `id` off everyone wearing it (in `only`, or everywhere).
    fn take_off(
        &self,
        mutable: &mut Mutable,
        id: Snowflake,
        only: Option<Snowflake>,
    ) -> Vec<Value> {
        let wearers: Vec<(Snowflake, Snowflake)> = mutable
            .cosmetics
            .worn
            .iter()
            .filter(|((guild, _), worn)| {
                only.is_none_or(|only| only == *guild)
                    && worn.nameplate.as_ref().is_some_and(|plate| plate.id == id)
            })
            .map(|(key, _)| *key)
            .collect();
        let mut events = Vec::new();
        for (guild, user) in wearers {
            let mut worn = mutable
                .cosmetics
                .worn
                .get(&(guild, user))
                .cloned()
                .unwrap_or_default();
            worn.nameplate = None;
            events.extend(self.wear(mutable, guild, user, worn));
        }
        // A blocked id that is a member's own banner comes off its personal slot there too
        // (the fork's `blocked` job, which `clearPatch` matches against both columns).
        if let Some(guild) = only {
            for user in mutable.cosmetics.personal.wearers_in(guild, id) {
                mutable.cosmetics.personal.take_off(guild, user);
                events.extend(self.refresh_shown(mutable, guild, user));
            }
        }
        events
    }

    /// `user` left `guild` (`CosmeticsCleanup.ts`, the `source_left` job): every banner of
    /// `guild` they wear in another community comes off there, with its
    /// `GUILD_MEMBER_UPDATE`. Applied at once, as the other clearing jobs are here.
    pub(crate) fn cosmetics_source_left(&self, guild: Snowflake, user: Snowflake) {
        if !self.cosmetics.advertised {
            return;
        }
        let events = {
            let mut mutable = self.lock();
            let cosmetics = &mutable.cosmetics;
            let wearing: Vec<Snowflake> = cosmetics
                .worn
                .iter()
                .filter(|((_, wearer), worn)| {
                    *wearer == user
                        && worn
                            .nameplate
                            .as_ref()
                            .and_then(|plate| cosmetics.nameplate(plate.id))
                            .is_some_and(|plate| plate.guild_id == Some(guild))
                })
                .map(|((elsewhere, _), _)| *elsewhere)
                .collect();
            let mut events = Vec::new();
            for elsewhere in wearing {
                let mut worn = mutable
                    .cosmetics
                    .worn
                    .get(&(elsewhere, user))
                    .cloned()
                    .unwrap_or_default();
                worn.nameplate = None;
                events.extend(self.wear(&mut mutable, elsewhere, user, worn));
            }
            events
        };
        self.send_member_updates(events);
    }

    fn send_member_updates(&self, events: Vec<Value>) {
        for event in events {
            self.dispatch("GUILD_MEMBER_UPDATE", event);
        }
    }

    /// `GUILD_NAMEPLATES_UPDATE` with the community's full list.
    fn send_nameplates(&self, mutable: &Mutable, guild: Snowflake) {
        let update = GuildNameplatesUpdate {
            guild_id: guild,
            nameplates: mutable.cosmetics.guild_list(guild),
        };
        self.dispatch("GUILD_NAMEPLATES_UPDATE", json!(update));
    }

    /// The wear check (`WearCheck.ts` `check`, steps 1–5 in order; step 4, the account's
    /// `feature_member_cosmetics`, always passes here): what to wear after `choice`, from
    /// `current`. `blocked_in` is the target community for step 3, `None` for "everywhere"
    /// (checked per community by the caller).
    fn check_wear(
        &self,
        mutable: &Mutable,
        user: Snowflake,
        choice: SetCosmetics,
        blocked_in: Option<Snowflake>,
    ) -> Result<Checked, Refused> {
        // Preset banners: a flag code and a preset code in one choice are refused whole, on
        // `preset`, before anything else (`refusesFlagAndPreset`; spec §4.3).
        if self.cosmetics.presets
            && matches!(choice.flag, Patch::Set(_))
            && matches!(choice.preset, Patch::Set(_))
        {
            return Err(invalid_preset());
        }
        let nameplate = match choice.nameplate_id {
            Patch::Keep => Patch::Keep,
            Patch::Clear => Patch::Clear,
            Patch::Set(id) => {
                let nameplate = mutable
                    .cosmetics
                    .nameplate(id)
                    .ok_or_else(unknown_nameplate)?;
                // Step 2: a community banner needs membership of its community now; a
                // non-member gets the answer an unknown id gets.
                if let Some(source) = nameplate.guild_id
                    && !self.cosmetics_member(mutable, source, user)
                {
                    return Err(unknown_nameplate());
                }
                if let Some(target) = blocked_in
                    && mutable
                        .cosmetics
                        .blocklists
                        .get(&target)
                        .is_some_and(|blocked| blocked.contains(&id))
                {
                    return Err(blocked());
                }
                Patch::Set(nameplate_ref(nameplate))
            }
        };
        let name_font = match choice.name_font_id {
            Patch::Keep => Patch::Keep,
            Patch::Clear => Patch::Clear,
            Patch::Set(id) => Patch::Set(font_ref(
                mutable.cosmetics.font(id).ok_or_else(unknown_font)?,
            )),
        };
        // Personal name banners (`WearCheck.check` P2–P4): one of the caller's own, available
        // banners (else `UNKNOWN_NAMEPLATE`, the answer for anyone else's id too), its slot
        // below their limit (else `MISSING_PERMISSIONS`), not blocked in the target. A server
        // without them reads no such key (as an old server, it ignores it).
        let personal = match choice.personal_nameplate_id {
            _ if !self.cosmetics.personal => Patch::Keep,
            Patch::Keep => Patch::Keep,
            Patch::Clear => Patch::Clear,
            Patch::Set(id) => {
                mutable.cosmetics.personal.check_wear(user, id)?;
                if let Some(target) = blocked_in
                    && mutable.cosmetics.blocks(target, id)
                {
                    return Err(blocked());
                }
                Patch::Set(id)
            }
        };
        // Flag banners: a code of the fork's list (else `INVALID_FORM_BODY` on `flag`). A
        // server without them reads no such key.
        let flag = match choice.flag {
            _ if !self.cosmetics.flags => Patch::Keep,
            Patch::Set(code) if !known_flag(&code) => {
                return Err(Refused::form("flag", "INVALID_FORMAT"));
            }
            other => other,
        };
        // Preset banners: a code of the fork's list (else `INVALID_FORM_BODY` on `preset`, as
        // its request schema answers), and the feature on for the user (else
        // `MISSING_PERMISSIONS`; clearing is always allowed). A server without them reads no
        // such key.
        let preset = match choice.preset {
            _ if !self.cosmetics.presets => Patch::Keep,
            Patch::Set(code) if !known_preset(&code) => return Err(invalid_preset()),
            Patch::Set(_) if !mutable.cosmetics.may_wear_preset(user) => {
                return Err(missing_permissions());
            }
            other => other,
        };
        Ok(Checked {
            nameplate,
            name_font,
            personal,
            flag,
            preset,
        })
    }

    /// `PUT /guilds/{g}/members/@me/cosmetics`: the member, with what it wears now.
    fn set_my_cosmetics(
        &self,
        user: Snowflake,
        guild: Snowflake,
        choice: SetCosmetics,
    ) -> Result<Value, Refused> {
        let (answer, event) = {
            let mut mutable = self.lock();
            if !self.cosmetics_member(&mutable, guild, user) {
                return Err(unknown_guild());
            }
            let checked = self.check_wear(&mutable, user, choice, Some(guild))?;
            let current = mutable
                .cosmetics
                .worn
                .get(&(guild, user))
                .cloned()
                .unwrap_or_default();
            checked.apply_personal(&mut mutable, guild, user);
            let event = self.wear(&mut mutable, guild, user, checked.apply(current));
            let answer = self
                .cosmetics_member_json(&mutable, guild, user)
                .ok_or_else(unknown_member)?;
            (answer, event)
        };
        self.send_member_updates(event.into_iter().collect());
        Ok(answer)
    }

    /// `PUT /users/@me/cosmetics/everywhere`: the choice in every community of the user but
    /// those that block the banner.
    fn set_cosmetics_everywhere(
        &self,
        user: Snowflake,
        choice: SetCosmetics,
    ) -> Result<Value, Refused> {
        let counts = {
            let mut mutable = self.lock();
            let checked = self.check_wear(&mutable, user, choice, None)?;
            // The standing choice, for communities joined from now on (flag and preset only).
            let standing = mutable.cosmetics.standing.entry(user).or_default();
            checked.apply_standing(standing);
            let wanted = match choice.nameplate_id {
                Patch::Set(id) => Some(id),
                Patch::Keep | Patch::Clear => None,
            };
            let personal = match checked.personal {
                Patch::Set(id) => Some(id),
                Patch::Keep | Patch::Clear => None,
            };
            let mut guild_count = 0u32;
            let mut skipped = 0u32;
            let mut hidden = 0u32;
            let mut events = Vec::new();
            for guild in self.cosmetics_guilds_of(&mutable, user) {
                let blocks = wanted
                    .into_iter()
                    .chain(personal)
                    .any(|id| mutable.cosmetics.blocks(guild, id));
                if blocks {
                    skipped += 1;
                    continue;
                }
                guild_count += 1;
                if personal.is_some()
                    && self.nameplate_flags(&mutable, guild)
                        & crate::personal_nameplates::HIDE_PERSONAL
                        != 0
                {
                    hidden += 1;
                }
                let current = mutable
                    .cosmetics
                    .worn
                    .get(&(guild, user))
                    .cloned()
                    .unwrap_or_default();
                checked.apply_personal(&mut mutable, guild, user);
                events.extend(self.wear(&mut mutable, guild, user, checked.clone().apply(current)));
            }
            (guild_count, skipped, hidden, events)
        };
        let (guild_count, skipped, hidden, events) = counts;
        self.send_member_updates(events);
        let mut answer = json!({"guild_count": guild_count, "skipped_count": skipped});
        if self.cosmetics.personal {
            answer["hidden_count"] = json!(hidden);
        }
        Ok(answer)
    }

    /// `DELETE /guilds/{g}/members/{u}/cosmetics` by `actor`: MANAGE_NICKNAMES and the
    /// hierarchy over the member (`getGuildAuth` `checkTargetMember`).
    fn reset_cosmetics(
        &self,
        actor: Snowflake,
        guild: Snowflake,
        target: Snowflake,
        parts: ResetCosmetics,
    ) -> Result<(), Refused> {
        let event = {
            let mut mutable = self.lock();
            let view = self.member_view(&mutable, guild, actor)?;
            if !permissions::guild_permissions(&view, actor).contains(Permissions::MANAGE_NICKNAMES)
            {
                return Err(missing_permissions());
            }
            if actor != target {
                if permissions::member(&view, target).is_none() {
                    return Err(unknown_member());
                }
                if !crate::moderation::can_manage_target(&view, actor, target) {
                    return Err(missing_permissions());
                }
            }
            let mut worn = mutable
                .cosmetics
                .worn
                .get(&(guild, target))
                .cloned()
                .unwrap_or_default();
            if parts.nameplate {
                worn.nameplate = None;
                // A preset banner is a banner: "Reset banner" (and `{}`) takes it off too, no
                // new field (preset banners spec §4.2).
                worn.preset = None;
            }
            if parts.name_font {
                worn.name_font = None;
            }
            // `{flag}`, or an empty body, takes the flag off (flag banners).
            if parts.flag && self.cosmetics.flags {
                worn.flag = None;
            }
            // `{nameplate}` takes off both banner slots, `{personal_nameplate}` the member's
            // own only (personal name banners spec §5.3).
            if parts.nameplate || parts.personal_nameplate {
                mutable.cosmetics.personal.take_off(guild, target);
            }
            self.wear(&mut mutable, guild, target, worn)
        };
        self.send_member_updates(event.into_iter().collect());
        Ok(())
    }

    /// `GET /guilds/{g}/nameplates`.
    fn list_nameplates(&self, user: Snowflake, guild: Snowflake) -> Result<Value, Refused> {
        let mutable = self.lock();
        self.member_view(&mutable, guild, user)?;
        Ok(json!(mutable.cosmetics.guild_list(guild)))
    }

    /// `POST /guilds/{g}/nameplates`: CREATE_EXPRESSIONS, room in the community, a name and a
    /// picture the server takes.
    fn create_nameplate(
        &self,
        user: Snowflake,
        guild: Snowflake,
        body: &Value,
    ) -> Result<Value, Refused> {
        let mut mutable = self.lock();
        let view = self.member_view(&mutable, guild, user)?;
        if !permissions::guild_permissions(&view, user).contains(Permissions::CREATE_EXPRESSIONS) {
            return Err(missing_permissions());
        }
        let max = mutable.cosmetics.limits.max_guild_nameplates;
        let count = mutable.cosmetics.guilds.get(&guild).map_or(0, Vec::len);
        if u32::try_from(count).unwrap_or(u32::MAX) >= max {
            return Err(max_guild_nameplates(max));
        }
        let name = banner_name(&body["name"])?;
        let image = checked_upload(body, mutable.cosmetics.limits.upload_max_bytes)?;
        mutable.cosmetics.uploads += 1;
        let id = Snowflake(FIRST_UPLOAD_ID + mutable.cosmetics.uploads - 1);
        let asset = AssetHash::new(&image.hash).ok_or_else(format_refused)?;
        let uploader = self
            .partial_user(user)
            .and_then(|user| serde_json::from_value::<UserPartial>(user).ok());
        let nameplate = Nameplate {
            id,
            guild_id: Some(guild),
            name,
            animated: asset.is_animated(),
            asset,
            user: uploader,
            worn_by: None,
        };
        mutable
            .cosmetics
            .guilds
            .entry(guild)
            .or_default()
            .push(nameplate.clone());
        self.send_nameplates(&mutable, guild);
        Ok(json!(Nameplate {
            worn_by: Some(0),
            ..nameplate
        }))
    }

    /// The community's banner `id` and whether `user` may change it
    /// (`checkModifyExpressionPermission`: the uploader with CREATE_EXPRESSIONS, anyone with
    /// MANAGE_EXPRESSIONS).
    fn modifiable(
        &self,
        mutable: &Mutable,
        user: Snowflake,
        guild: Snowflake,
        id: Snowflake,
    ) -> Result<(), Refused> {
        let view = self.member_view(mutable, guild, user)?;
        let nameplate = mutable
            .cosmetics
            .guilds
            .get(&guild)
            .into_iter()
            .flatten()
            .find(|nameplate| nameplate.id == id)
            .ok_or_else(unknown_nameplate)?;
        let mine = permissions::guild_permissions(&view, user);
        let uploader = nameplate.user.as_ref().map(|uploader| uploader.id) == Some(user);
        let allowed = mine.contains(Permissions::MANAGE_EXPRESSIONS)
            || (uploader && mine.contains(Permissions::CREATE_EXPRESSIONS));
        if allowed {
            Ok(())
        } else {
            Err(missing_permissions())
        }
    }

    /// `PATCH /guilds/{g}/nameplates/{id}`: only `name`.
    fn rename_nameplate(
        &self,
        user: Snowflake,
        guild: Snowflake,
        id: Snowflake,
        body: &Value,
    ) -> Result<Value, Refused> {
        let mut mutable = self.lock();
        self.modifiable(&mutable, user, guild, id)?;
        let fields = body.as_object().ok_or_else(invalid_body)?;
        // The body has only `name`; `image` and anything else are refused.
        if fields.keys().any(|key| key.as_str() != "name") {
            return Err(invalid_body());
        }
        let name = banner_name(&body["name"])?;
        let renamed = mutable
            .cosmetics
            .guilds
            .get_mut(&guild)
            .into_iter()
            .flatten()
            .find(|nameplate| nameplate.id == id)
            .map(|nameplate| {
                nameplate.name = name;
                nameplate.clone()
            })
            .ok_or_else(unknown_nameplate)?;
        let worn_by = mutable.cosmetics.worn_by(id);
        self.send_nameplates(&mutable, guild);
        Ok(json!(Nameplate {
            worn_by: Some(worn_by),
            ..renamed
        }))
    }

    /// `DELETE /guilds/{g}/nameplates/{id}`: gone from the list, taken off every wearer.
    fn delete_nameplate(
        &self,
        user: Snowflake,
        guild: Snowflake,
        id: Snowflake,
    ) -> Result<(), Refused> {
        let events = {
            let mut mutable = self.lock();
            self.modifiable(&mutable, user, guild, id)?;
            self.remove_nameplate(&mut mutable, guild, id)
        };
        self.send_member_updates(events);
        Ok(())
    }

    /// Takes banner `id` out of `guild`'s list and off its wearers; sends the list.
    fn remove_nameplate(
        &self,
        mutable: &mut Mutable,
        guild: Snowflake,
        id: Snowflake,
    ) -> Vec<Value> {
        if let Some(list) = mutable.cosmetics.guilds.get_mut(&guild) {
            list.retain(|nameplate| nameplate.id != id);
        }
        let events = self.take_off(mutable, id, None);
        self.send_nameplates(mutable, guild);
        events
    }

    /// `GET /guilds/{g}/nameplate-blocklist` (MANAGE_GUILD).
    fn blocklist(&self, user: Snowflake, guild: Snowflake) -> Result<Value, Refused> {
        let mutable = self.lock();
        let view = self.member_view(&mutable, guild, user)?;
        if !permissions::guild_permissions(&view, user).contains(Permissions::MANAGE_GUILD) {
            return Err(missing_permissions());
        }
        Ok(json!(NameplateBlocklist {
            nameplate_ids: mutable
                .cosmetics
                .blocklists
                .get(&guild)
                .into_iter()
                .flatten()
                .copied()
                .collect(),
        }))
    }

    /// `PUT /guilds/{g}/nameplate-blocklist` (MANAGE_GUILD): replaces the list (at most 200,
    /// ids unchecked) and takes each newly blocked banner off its wearers here.
    fn set_blocklist(
        &self,
        user: Snowflake,
        guild: Snowflake,
        body: &Value,
    ) -> Result<Value, Refused> {
        let (answer, events) = {
            let mut mutable = self.lock();
            let view = self.member_view(&mutable, guild, user)?;
            if !permissions::guild_permissions(&view, user).contains(Permissions::MANAGE_GUILD) {
                return Err(missing_permissions());
            }
            let ids: Vec<Snowflake> = body["nameplate_ids"]
                .as_array()
                .ok_or_else(|| Refused::form("nameplate_ids", "BASE_TYPE_REQUIRED"))?
                .iter()
                .map(|id| {
                    snowflake(id).ok_or_else(|| Refused::form("nameplate_ids", "SNOWFLAKE_TYPE"))
                })
                .collect::<Result<_, _>>()?;
            let ids: BTreeSet<Snowflake> = ids.into_iter().collect();
            if ids.len() > MAX_BLOCKLIST {
                return Err(Refused::form_message(
                    "nameplate_ids",
                    "BASE_TYPE_BAD_LENGTH",
                    &format!("Must be between 0 and {MAX_BLOCKLIST} in length."),
                ));
            }
            let before = mutable
                .cosmetics
                .blocklists
                .insert(guild, ids.clone())
                .unwrap_or_default();
            let mut events = Vec::new();
            for id in ids.difference(&before) {
                events.extend(self.take_off(&mut mutable, *id, Some(guild)));
            }
            let answer = json!(NameplateBlocklist {
                nameplate_ids: ids.into_iter().collect(),
            });
            (answer, events)
        };
        self.send_member_updates(events);
        Ok(answer)
    }

    /// The names of the scenario's cosmetics steps, in file order.
    pub(crate) fn cosmetics_step_names(&self) -> Vec<String> {
        self.cosmetics
            .steps
            .iter()
            .map(|step| step.name().to_owned())
            .collect()
    }

    /// Plays the scenario's cosmetics step called `name`.
    pub(crate) fn run_cosmetics_step(&self, name: &str) -> Result<(), CosmeticsScriptError> {
        if !self.cosmetics.advertised {
            return Err(CosmeticsScriptError::NotAdvertised);
        }
        let step = self
            .cosmetics
            .steps
            .iter()
            .find(|step| step.name() == name)
            .ok_or_else(|| CosmeticsScriptError::UnknownStep(name.to_owned()))?;
        self.play_cosmetics_step(step);
        Ok(())
    }

    fn play_cosmetics_step(&self, step: &Step) {
        let (guild, add, remove) = match step {
            Step::Nameplates {
                guild, add, remove, ..
            } => (*guild, add, remove),
            Step::PersonalReplace {
                user, slot, asset, ..
            } => {
                self.replace_personal(*user, *slot, asset.clone());
                return;
            }
        };
        let events = {
            let mut mutable = self.lock();
            let list = mutable.cosmetics.guilds.entry(guild).or_default();
            for added in add {
                match list.iter_mut().find(|known| known.id == added.id) {
                    Some(known) => *known = added.clone(),
                    None => list.push(added.clone()),
                }
            }
            let mut events = Vec::new();
            for id in remove {
                if let Some(list) = mutable.cosmetics.guilds.get_mut(&guild) {
                    list.retain(|nameplate| nameplate.id != *id);
                }
                events.extend(self.take_off(&mut mutable, *id, None));
            }
            self.send_nameplates(&mutable, guild);
            events
        };
        self.send_member_updates(events);
    }

    /// Starts the timed cosmetics steps, once per server, relative to the first `READY`.
    pub(crate) fn start_cosmetics_timeline(world: &Arc<World>) {
        if !world.cosmetics.advertised
            || world
                .cosmetics
                .timeline_started
                .swap(true, Ordering::SeqCst)
        {
            return;
        }
        let mut timed: Vec<(Duration, usize)> = world
            .cosmetics
            .steps
            .iter()
            .enumerate()
            .filter_map(|(at, step)| Some((step.after()?, at)))
            .collect();
        if timed.is_empty() {
            return;
        }
        timed.sort_by_key(|(after, _)| *after);
        let world = Arc::clone(world);
        let mut shutdown = world.shutdown.clone();
        let started = tokio::time::Instant::now();
        tokio::spawn(async move {
            let play = async {
                for (after, at) in timed {
                    tokio::time::sleep_until(started + after).await;
                    if let Some(step) = world.cosmetics.steps.get(at) {
                        world.play_cosmetics_step(step);
                    }
                }
            };
            tokio::select! {
                () = play => {}
                _ = shutdown.changed() => {}
            }
        });
    }
}

/// A checked choice: what to put on (`Set`), take off (`Clear`) or leave (`Keep`).
#[derive(Clone)]
struct Checked {
    nameplate: Patch<NameplateRef>,
    name_font: Patch<NameFontRef>,
    /// The member's own banner (personal name banners).
    personal: Patch<Snowflake>,
    /// The member's flag (flag banners).
    flag: Patch<FlagCode>,
    /// The member's preset banner (preset banners).
    preset: Patch<PresetCode>,
}

impl Checked {
    /// Stores the personal part of the choice in `guild`.
    fn apply_personal(&self, mutable: &mut Mutable, guild: Snowflake, user: Snowflake) {
        match self.personal {
            Patch::Keep => {}
            Patch::Clear => mutable.cosmetics.personal.take_off(guild, user),
            Patch::Set(id) => mutable.cosmetics.personal.put_on(guild, user, id),
        }
    }

    fn apply(self, mut current: MemberCosmetics) -> MemberCosmetics {
        match self.nameplate {
            Patch::Keep => {}
            Patch::Clear => current.nameplate = None,
            Patch::Set(nameplate) => current.nameplate = Some(nameplate),
        }
        match self.name_font {
            Patch::Keep => {}
            Patch::Clear => current.name_font = None,
            Patch::Set(font) => current.name_font = Some(font),
        }
        match self.flag {
            Patch::Keep => {}
            Patch::Clear => current.flag = None,
            Patch::Set(code) => current.flag = Some(code),
        }
        match self.preset {
            Patch::Keep => {}
            Patch::Clear => current.preset = None,
            Patch::Set(code) => current.preset = Some(code),
        }
        // One of flag and preset (the fork's row builder, spec §4.3): a code clears the other;
        // `null` clears only its own.
        if matches!(self.flag, Patch::Set(_)) {
            current.preset = None;
        }
        if matches!(self.preset, Patch::Set(_)) {
            current.flag = None;
        }
        current
    }

    /// The flag and preset parts of the choice in a standing choice, by the same rule.
    fn apply_standing(&self, standing: &mut Standing) {
        let worn = Self {
            nameplate: Patch::Keep,
            name_font: Patch::Keep,
            personal: Patch::Keep,
            flag: self.flag,
            preset: self.preset,
        }
        .apply(MemberCosmetics {
            flag: standing.flag,
            preset: standing.preset,
            ..MemberCosmetics::default()
        });
        standing.flag = worn.flag;
        standing.preset = worn.preset;
    }
}

/// The media proxy's cosmetics paths (below the media endpoint), on a server that has
/// cosmetics: `nameplates/{id}/{hash}.webp` and `cosmetic-fonts/{id}/{asset}.{ttf|otf}`.
/// `None` for any other path, and for these on a server without cosmetics (a 404 then).
pub(crate) fn media(world: &World, path: &str, animated: Option<bool>) -> Option<Response> {
    if !world.cosmetics.advertised {
        return None;
    }
    let segments: Vec<&str> = path.trim_start_matches('/').split('/').collect();
    match segments.as_slice() {
        ["nameplates", id, file] => {
            let id: Snowflake = id.parse().ok().filter(|id: &Snowflake| id.0 != 0)?;
            let hash = AssetHash::new(file.strip_suffix(".webp")?)?;
            let animate = hash.is_animated() && animated.unwrap_or(true);
            // A member's own banner: its picture follows its hash, so a replace draws a new
            // one (the still and the animation's first frame alike).
            let personal =
                world.cosmetics.personal && world.lock().cosmetics.personal.is_banner(id);
            let frames = if personal {
                crate::images::personal_nameplate_frames(id, hash.still(), animate)
            } else {
                crate::images::nameplate_frames(id, animate)
            };
            let body = if animate {
                crate::images::animated_webp(&frames, crate::images::NAMEPLATE_FRAME_DELAY_MS)?
            } else {
                crate::images::still_webp(frames.first()?)
            };
            Some(
                (
                    [
                        (CONTENT_TYPE, "image/webp"),
                        (CACHE_CONTROL, "public, max-age=31536000, immutable"),
                    ],
                    body,
                )
                    .into_response(),
            )
        }
        ["cosmetic-fonts", id, file] => {
            let id: Snowflake = id.parse().ok()?;
            let font = world.cosmetics.fonts.get(&id)?;
            let (asset, extension) = file.rsplit_once('.')?;
            if asset != font.asset.as_str() || extension != font.format.extension() {
                return None;
            }
            let content_type = match font.format {
                FontFormat::Ttf => "font/ttf",
                FontFormat::Otf => "font/otf",
            };
            Some(
                (
                    [
                        (CONTENT_TYPE, content_type),
                        (CACHE_CONTROL, "public, max-age=31536000, immutable"),
                        (X_CONTENT_TYPE_OPTIONS, "nosniff"),
                    ],
                    font.bytes.clone(),
                )
                    .into_response(),
            )
        }
        _ => None,
    }
}

/// The routes of member cosmetics, served only by a server that has them.
pub(crate) fn routes() -> Router<Arc<World>> {
    Router::new()
        .route("/api/v1/cosmetics/catalogue", get(catalogue))
        .route(
            "/api/v1/guilds/{guild}/nameplates",
            get(list_nameplates).post(create_nameplate),
        )
        .route(
            "/api/v1/guilds/{guild}/nameplates/{nameplate}",
            patch(rename_nameplate).delete(delete_nameplate),
        )
        .route(
            "/api/v1/guilds/{guild}/members/@me/cosmetics",
            put(set_my_cosmetics).get(crate::personal_nameplates::my_guild_cosmetics),
        )
        .route(
            "/api/v1/users/@me/cosmetics/everywhere",
            put(set_cosmetics_everywhere),
        )
        .route(
            "/api/v1/guilds/{guild}/members/{user}/cosmetics",
            axum::routing::delete(reset_cosmetics),
        )
        .route(
            "/api/v1/guilds/{guild}/nameplate-blocklist",
            get(blocklist).put(set_blocklist),
        )
}

/// The signed-in user of the request's token, or the answer to send.
#[expect(
    clippy::result_large_err,
    reason = "the error is the HTTP response to send"
)]
fn caller(world: &World, headers: &HeaderMap) -> Result<Snowflake, Response> {
    let persona = authorize_persona(world, headers)?;
    Ok(world.persona(persona).user_id)
}

/// A snowflake from the path; anything else is an unknown `what`.
fn path_id(raw: &str, unknown: fn() -> Refused) -> Result<Snowflake, Refused> {
    raw.parse().map_err(|_| unknown())
}

fn answer(result: Result<Value, Refused>) -> Response {
    match result {
        Ok(value) => Json(value).into_response(),
        Err(refusal) => refused(refusal),
    }
}

fn no_content(result: Result<(), Refused>) -> Response {
    match result {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(refusal) => refused(refusal),
    }
}

async fn catalogue(State(world): State<Arc<World>>, headers: HeaderMap) -> Response {
    if let Err(response) = caller(&world, &headers) {
        return response;
    }
    let catalogue = world.lock().cosmetics.catalogue();
    Json(json!(catalogue)).into_response()
}

async fn list_nameplates(
    State(world): State<Arc<World>>,
    UrlPath(guild): UrlPath<String>,
    headers: HeaderMap,
) -> Response {
    let user = match caller(&world, &headers) {
        Ok(user) => user,
        Err(response) => return response,
    };
    answer(path_id(&guild, unknown_guild).and_then(|guild| world.list_nameplates(user, guild)))
}

async fn create_nameplate(
    State(world): State<Arc<World>>,
    UrlPath(guild): UrlPath<String>,
    headers: HeaderMap,
    bytes: Bytes,
) -> Response {
    let user = match caller(&world, &headers) {
        Ok(user) => user,
        Err(response) => return response,
    };
    answer(path_id(&guild, unknown_guild).and_then(|guild| {
        let body = body(&bytes)?;
        world.create_nameplate(user, guild, &body)
    }))
}

async fn rename_nameplate(
    State(world): State<Arc<World>>,
    UrlPath((guild, nameplate)): UrlPath<(String, String)>,
    headers: HeaderMap,
    bytes: Bytes,
) -> Response {
    let user = match caller(&world, &headers) {
        Ok(user) => user,
        Err(response) => return response,
    };
    answer((|| -> Result<Value, Refused> {
        let guild = path_id(&guild, unknown_guild)?;
        let nameplate = path_id(&nameplate, unknown_nameplate)?;
        world.rename_nameplate(user, guild, nameplate, &body(&bytes)?)
    })())
}

async fn delete_nameplate(
    State(world): State<Arc<World>>,
    UrlPath((guild, nameplate)): UrlPath<(String, String)>,
    headers: HeaderMap,
) -> Response {
    let user = match caller(&world, &headers) {
        Ok(user) => user,
        Err(response) => return response,
    };
    no_content((|| -> Result<(), Refused> {
        let guild = path_id(&guild, unknown_guild)?;
        let nameplate = path_id(&nameplate, unknown_nameplate)?;
        world.delete_nameplate(user, guild, nameplate)
    })())
}

/// A `SetCosmetics` body; anything that does not read as one is `INVALID_FORM_BODY`. A
/// `preset` that is not a code is refused on `preset` by a server with preset banners, and
/// ignored by one without (an unknown key, as an old server reads it).
fn choice(world: &World, bytes: &Bytes) -> Result<SetCosmetics, Refused> {
    let mut body = body(bytes)?;
    if let Some(fields) = body.as_object_mut() {
        if !world.cosmetics.presets {
            fields.remove("preset");
        } else if fields.get("preset").is_some_and(|preset| {
            !preset.is_null() && preset.as_str().and_then(PresetCode::new).is_none()
        }) {
            return Err(invalid_preset());
        }
    }
    serde_json::from_value(body).map_err(|_| invalid_body())
}

async fn set_my_cosmetics(
    State(world): State<Arc<World>>,
    UrlPath(guild): UrlPath<String>,
    headers: HeaderMap,
    bytes: Bytes,
) -> Response {
    let user = match caller(&world, &headers) {
        Ok(user) => user,
        Err(response) => return response,
    };
    answer((|| -> Result<Value, Refused> {
        let guild = path_id(&guild, unknown_guild)?;
        world.set_my_cosmetics(user, guild, choice(&world, &bytes)?)
    })())
}

async fn set_cosmetics_everywhere(
    State(world): State<Arc<World>>,
    headers: HeaderMap,
    bytes: Bytes,
) -> Response {
    let user = match caller(&world, &headers) {
        Ok(user) => user,
        Err(response) => return response,
    };
    match choice(&world, &bytes).and_then(|choice| world.set_cosmetics_everywhere(user, choice)) {
        Ok(value) => (StatusCode::ACCEPTED, Json(value)).into_response(),
        Err(refusal) => refused(refusal),
    }
}

async fn reset_cosmetics(
    State(world): State<Arc<World>>,
    UrlPath((guild, target)): UrlPath<(String, String)>,
    headers: HeaderMap,
    bytes: Bytes,
) -> Response {
    let user = match caller(&world, &headers) {
        Ok(user) => user,
        Err(response) => return response,
    };
    no_content((|| -> Result<(), Refused> {
        let guild = path_id(&guild, unknown_guild)?;
        let target = path_id(&target, unknown_member)?;
        // An empty body (or `{}`) takes both off, as the server reads it.
        let parts: ResetCosmetics =
            serde_json::from_value(body(&bytes)?).map_err(|_| invalid_body())?;
        world.reset_cosmetics(user, guild, target, parts)
    })())
}

async fn blocklist(
    State(world): State<Arc<World>>,
    UrlPath(guild): UrlPath<String>,
    headers: HeaderMap,
) -> Response {
    let user = match caller(&world, &headers) {
        Ok(user) => user,
        Err(response) => return response,
    };
    answer(path_id(&guild, unknown_guild).and_then(|guild| world.blocklist(user, guild)))
}

async fn set_blocklist(
    State(world): State<Arc<World>>,
    UrlPath(guild): UrlPath<String>,
    headers: HeaderMap,
    bytes: Bytes,
) -> Response {
    let user = match caller(&world, &headers) {
        Ok(user) => user,
        Err(response) => return response,
    };
    answer((|| -> Result<Value, Refused> {
        let guild = path_id(&guild, unknown_guild)?;
        world.set_blocklist(user, guild, &body(&bytes)?)
    })())
}
