//! Personal name banners (personal name banners client plan, Task 5; spec §5, §9 "Devserver
//! fakes"): a banner a member uploads for themselves and wears in the communities they
//! choose, as the fork's `feat-personal-nameplates` serves them
//! (`fluxer_api/src/api/cosmetics/PersonalNameplate{Controller,Service}.ts`,
//! `PersonalDisplaySwitch.ts`, `fluxer_docs/.../member-cosmetics.mdx` "Personal name banners").
//!
//! A scenario's `[cosmetics.personal]` table (beside `[cosmetics]`, which must advertise member
//! cosmetics) says what the server has:
//!
//! - `advertised = true`: `features.personal_nameplates: true` in the discovery document,
//!   `personal_nameplates` in every READY's `gateway_features`, `nameplate_flags` on every guild
//!   object (0 included), and the routes below. Without it the server is the fork before this
//!   release: none of that, every route below a 404 as any unknown route, `personal_nameplate_id`
//!   in a body ignored.
//! - Routes, all keyed by the caller's **slot**, never a banner id: `GET /users/@me/nameplates`
//!   (`{nameplates, limits}`), `POST /users/@me/nameplates` `{image}` (the lowest empty slot below
//!   the limit; `MAX_PERSONAL_NAMEPLATES` when full, `MISSING_PERMISSIONS` at limit 0, 503
//!   `SERVICE_UNAVAILABLE` with `Retry-After: 5` while that slot is still being removed),
//!   `PUT /users/@me/nameplates/{slot}` `{image}` (a new picture, the same id),
//!   `DELETE /users/@me/nameplates/{slot}` (204; taken off every wearer at once, the slot kept
//!   with its id and "being removed" for `removing_ms`), and
//!   `GET /guilds/{g}/members/@me/cosmetics`.
//! - Wearing: `personal_nameplate_id` on `PUT /guilds/{g}/members/@me/cosmetics` and
//!   `PUT /users/@me/cosmetics/everywhere` (with `hidden_count`), `personal_nameplate` on the
//!   moderator reset (`nameplate` takes off both slots), checked as `WearCheck` P2–P4.
//! - What members see (spec §5.5): the member's own banner, `personal: true`, where they wear it,
//!   the community's `HIDE_PERSONAL_NAMEPLATES` (bit 0) is clear, the banner is theirs and
//!   available, its slot below their limit, and not on the community's blocklist; otherwise the
//!   community slot, the fallback.
//! - `PATCH /guilds/{g}` takes `nameplate_flags` with bit 0 only (any other bit is
//!   `INVALID_FORM_BODY`); the stored value's other bits stay; a change re-sends every wearer's
//!   member there.
//!
//! - Uploads and replaces share the fork's `PERSONAL_NAMEPLATE_UPLOAD` limit (#1522): 5 per user
//!   in 10 minutes (`upload_limit`, `upload_window_ms`), every request counted, refused ones
//!   too, as the fork's route middleware counts them; past it a 429 `RATE_LIMITED` with
//!   `Retry-After` (whole seconds) and `retry_after`.
//! - `encode_busy = true` plays a full encode queue (the fork's `NameplateImageService` past
//!   `NAMEPLATE_ENCODE_QUEUE_WAIT_MS`): an upload or replace that passes its checks answers 503
//!   `SERVICE_UNAVAILABLE` with `Retry-After: 5` (`cosmetics_personal_busy`).
//!
//! Simplifications: the jobs (replace, delete, display switch) run at once; no other rate
//! limit (the fork's deletes, lists and 4 display flips per 10 minutes); the picture is not
//! converted (the media path draws it from the banner's id and hash).

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::Bytes;
use axum::extract::{Path as UrlPath, State};
use axum::http::header::RETRY_AFTER;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, put};
use fluxer_proto::Snowflake;
use fluxer_proto::models::{AssetHash, NameplateRef, PERSONAL_NAMEPLATES_CEILING};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::chat::Refused;
use crate::http::{authorize_persona, refused};
use crate::scenario::{Mutable, World};

/// The discovery feature (`features.personal_nameplates`).
pub(crate) const PERSONAL_NAMEPLATES: &str = "personal_nameplates";
/// `HIDE_PERSONAL_NAMEPLATES`, bit 0 of a guild's `nameplate_flags`.
pub(crate) const HIDE_PERSONAL: u32 = 1;
/// The bits a `PATCH /guilds/{g}` may write today.
const FLAGS_SUPPORTED: u32 = HIDE_PERSONAL;
/// The fork's default `max_personal_nameplates`.
const DEFAULT_MAX: u8 = 1;
/// How long a deleted slot is "being removed" by default.
const DEFAULT_REMOVING_MS: u64 = 2_000;
/// The wait a busy slot names (`Retry-After`).
const BUSY_RETRY_AFTER_S: u64 = 5;
/// The fork's `PERSONAL_NAMEPLATE_UPLOAD` limit: uploads and replaces per user and window.
const DEFAULT_UPLOAD_LIMIT: u32 = 5;
const DEFAULT_UPLOAD_WINDOW_MS: u64 = 600_000;
/// The wait a full encode queue names (`ENCODE_RETRY_AFTER_SECONDS`).
const ENCODE_RETRY_AFTER_S: u64 = 5;
/// Ids handed to slots used for the first time while the server runs.
const FIRST_SLOT_ID: u64 = 1_447_000_000_000_000_001;

/// `[cosmetics.personal]` of a scenario.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PersonalConfig {
    #[serde(default)]
    advertised: bool,
    /// Everyone's `max_personal_nameplates` but the `[[…limit]]` users' (1 when absent).
    #[serde(default)]
    max_personal_nameplates: Option<u8>,
    /// How long a deleted slot answers 503 to an upload into it, in milliseconds.
    #[serde(default)]
    removing_ms: Option<u64>,
    /// Uploads and replaces each user may send per window (5 when absent; 0: no limit).
    #[serde(default)]
    upload_limit: Option<u32>,
    /// The window of `upload_limit`, in milliseconds (10 minutes when absent).
    #[serde(default)]
    upload_window_ms: Option<u64>,
    /// The encode queue is full: an upload or replace that passes its checks answers 503.
    #[serde(default)]
    encode_busy: bool,
    /// `nameplate_flags` of the guilds that have some, by guild id; every other guild sends 0.
    #[serde(default)]
    nameplate_flags: BTreeMap<Snowflake, u32>,
    #[serde(default, rename = "limit")]
    limits: Vec<LimitConfig>,
    #[serde(default, rename = "banner")]
    banners: Vec<BannerConfig>,
}

impl PersonalConfig {
    /// `guild`'s `nameplate_flags` when the server starts.
    pub(crate) fn flags(&self, guild: Snowflake) -> u32 {
        self.nameplate_flags.get(&guild).copied().unwrap_or(0)
    }
}

/// `[[cosmetics.personal.limit]]`: one user's `max_personal_nameplates`.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct LimitConfig {
    user_id: Snowflake,
    max: u8,
}

/// `[[cosmetics.personal.banner]]`: a banner a user has when the server starts.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct BannerConfig {
    user_id: Snowflake,
    slot: u8,
    id: Snowflake,
    asset: AssetHash,
}

/// One slot of a user: its id for the life of the account, its picture (`None`: empty), and
/// when it was deleted.
#[derive(Clone, Debug)]
struct Slot {
    id: Snowflake,
    asset: Option<AssetHash>,
    deleted_at: Option<Instant>,
}

/// Members' own banners, in [`CosmeticsState`](crate::cosmetics::CosmeticsState).
#[derive(Debug, Default)]
pub(crate) struct PersonalBanners {
    advertised: bool,
    default_max: u8,
    limits: HashMap<Snowflake, u8>,
    removing: Duration,
    /// Every slot ever used, by owner and slot.
    slots: BTreeMap<(Snowflake, u8), Slot>,
    /// What each member chose, by guild and user.
    worn: BTreeMap<(Snowflake, Snowflake), Snowflake>,
    /// Slots used for the first time so far.
    new_slots: u64,
    /// `upload_limit` and its window.
    upload_limit: u32,
    upload_window: Duration,
    /// When each user's uploads and replaces of the current window came, oldest first.
    uploads: HashMap<Snowflake, VecDeque<Instant>>,
    /// The encode queue is full.
    encode_busy: bool,
}

impl PersonalBanners {
    pub(crate) fn load(config: &PersonalConfig) -> Result<Self, String> {
        let mut banners = Self {
            advertised: config.advertised,
            default_max: config.max_personal_nameplates.unwrap_or(DEFAULT_MAX),
            limits: config
                .limits
                .iter()
                .map(|limit| (limit.user_id, limit.max))
                .collect(),
            removing: Duration::from_millis(config.removing_ms.unwrap_or(DEFAULT_REMOVING_MS)),
            upload_limit: config.upload_limit.unwrap_or(DEFAULT_UPLOAD_LIMIT),
            upload_window: Duration::from_millis(
                config.upload_window_ms.unwrap_or(DEFAULT_UPLOAD_WINDOW_MS),
            ),
            encode_busy: config.encode_busy,
            ..Self::default()
        };
        for banner in &config.banners {
            if banner.slot >= PERSONAL_NAMEPLATES_CEILING {
                return Err(format!("personal banner slot {} is not 0-9", banner.slot));
            }
            if banners.by_id(banner.id).is_some() {
                return Err(format!("personal banner {} is listed twice", banner.id));
            }
            banners.slots.insert(
                (banner.user_id, banner.slot),
                Slot {
                    id: banner.id,
                    asset: Some(banner.asset.clone()),
                    deleted_at: None,
                },
            );
        }
        Ok(banners)
    }

    pub(crate) fn advertised(&self) -> bool {
        self.advertised
    }

    /// Counts an upload or replace of `user` against the limit, or the wait until the oldest
    /// one of the window leaves it when the limit is reached (that request is not counted).
    fn take_upload(&mut self, user: Snowflake) -> Result<(), Duration> {
        if self.upload_limit == 0 {
            return Ok(());
        }
        let window = self.upload_window;
        let now = Instant::now();
        let recent = self.uploads.entry(user).or_default();
        while recent
            .front()
            .is_some_and(|at| now.duration_since(*at) >= window)
        {
            recent.pop_front();
        }
        if recent.len() >= self.upload_limit as usize {
            let oldest = recent.front().copied().unwrap_or(now);
            return Err(window.saturating_sub(now.duration_since(oldest)));
        }
        recent.push_back(now);
        Ok(())
    }

    fn limit(&self, user: Snowflake) -> u8 {
        self.limits.get(&user).copied().unwrap_or(self.default_max)
    }

    /// The slot holding banner `id`: its owner and number.
    fn by_id(&self, id: Snowflake) -> Option<((Snowflake, u8), &Slot)> {
        self.slots
            .iter()
            .find(|(_, slot)| slot.id == id)
            .map(|(key, slot)| (*key, slot))
    }

    /// Whether `id` is a member's own banner (one that ever had a picture).
    pub(crate) fn is_banner(&self, id: Snowflake) -> bool {
        self.by_id(id).is_some()
    }

    /// A wearing entry of the scenario: `user` wears `id` in `guild`.
    pub(crate) fn wear_at_load(
        &mut self,
        guild: Snowflake,
        user: Snowflake,
        id: Snowflake,
    ) -> Result<(), String> {
        match self.by_id(id) {
            Some(((owner, _), _)) if owner == user => {
                self.worn.insert((guild, user), id);
                Ok(())
            }
            _ => Err(format!(
                "user {user} wears personal banner {id}, not theirs"
            )),
        }
    }

    /// The wear check of `personal_nameplate_id` for `user` (P2, P3).
    pub(crate) fn check_wear(&self, user: Snowflake, id: Snowflake) -> Result<(), Refused> {
        match self.by_id(id) {
            Some(((owner, slot), Slot { asset: Some(_), .. })) if owner == user => {
                if slot < self.limit(user) {
                    Ok(())
                } else {
                    Err(missing_permissions())
                }
            }
            _ => Err(unknown_nameplate()),
        }
    }

    pub(crate) fn put_on(&mut self, guild: Snowflake, user: Snowflake, id: Snowflake) {
        self.worn.insert((guild, user), id);
    }

    pub(crate) fn take_off(&mut self, guild: Snowflake, user: Snowflake) {
        self.worn.remove(&(guild, user));
    }

    /// The members of `guild` who chose banner `id`.
    pub(crate) fn wearers_in(&self, guild: Snowflake, id: Snowflake) -> Vec<Snowflake> {
        self.worn
            .iter()
            .filter(|((at, _), worn)| *at == guild && **worn == id)
            .map(|((_, user), _)| *user)
            .collect()
    }

    /// Everyone who chose banner `id`, by guild and user.
    fn wearers(&self, id: Snowflake) -> Vec<(Snowflake, Snowflake)> {
        self.worn
            .iter()
            .filter(|(_, worn)| **worn == id)
            .map(|(key, _)| *key)
            .collect()
    }

    /// The members of `guild` who chose a banner of their own.
    fn choosers_in(&self, guild: Snowflake) -> Vec<Snowflake> {
        self.worn
            .keys()
            .filter(|(at, _)| *at == guild)
            .map(|(_, user)| *user)
            .collect()
    }

    /// What `user`'s payloads in `guild` show of their own banner, with the community's
    /// `flags`: the resolve rule of spec §5.5. `blocked` says whether the community blocks an
    /// id.
    pub(crate) fn shown_ref(
        &self,
        flags: u32,
        guild: Snowflake,
        user: Snowflake,
        blocked: impl Fn(Snowflake) -> bool,
    ) -> Option<NameplateRef> {
        if !self.advertised || flags & HIDE_PERSONAL != 0 {
            return None;
        }
        let id = *self.worn.get(&(guild, user))?;
        let ((owner, slot), found) = self.by_id(id)?;
        let asset = found.asset.clone()?;
        (owner == user && slot < self.limit(user) && !blocked(id)).then_some(NameplateRef {
            id,
            asset,
            personal: true,
        })
    }

    /// The user's banners in slot order, as `GET /users/@me/nameplates` lists them.
    fn list(&self, user: Snowflake, upload_max_bytes: u64) -> Value {
        let nameplates: Vec<Value> = self
            .slots
            .range((user, 0)..=(user, u8::MAX))
            .filter_map(|((_, slot), found)| {
                Some(self.json(*slot, found.id, found.asset.as_ref()?))
            })
            .collect();
        json!({
            "nameplates": nameplates,
            "limits": {
                "max_personal_nameplates": self.limit(user),
                "upload_max_bytes": upload_max_bytes,
            },
        })
    }

    /// One banner as the routes answer it.
    fn json(&self, slot: u8, id: Snowflake, asset: &AssetHash) -> Value {
        let worn = self.worn.values().filter(|worn| **worn == id).count();
        json!({
            "id": id,
            "asset": asset,
            "animated": asset.is_animated(),
            "slot": slot,
            "worn_in_count": worn,
        })
    }

    /// The id of `user`'s `slot`, given one for the first time when needed.
    fn slot_id(&mut self, user: Snowflake, slot: u8) -> Snowflake {
        if let Some(found) = self.slots.get(&(user, slot)) {
            return found.id;
        }
        let id = Snowflake(FIRST_SLOT_ID + self.new_slots);
        self.new_slots += 1;
        id
    }
}

/// What an upload or replace that passed its checks did.
enum Written {
    /// The banner as the route answers it.
    Done(Value),
    /// The slot is still being removed (503, [`busy`]).
    Removing,
    /// The encode queue is full (503, [`encoder_busy`]).
    EncoderBusy,
}

impl Written {
    fn into_response(self) -> Response {
        match self {
            Self::Done(value) => axum::Json(value).into_response(),
            Self::Removing => busy(),
            Self::EncoderBusy => encoder_busy(),
        }
    }
}

fn unknown_nameplate() -> Refused {
    Refused::new(404, "UNKNOWN_NAMEPLATE", "Unknown name banner.")
}

fn missing_permissions() -> Refused {
    Refused::new(
        403,
        "MISSING_PERMISSIONS",
        "You don't have the permissions required to perform this action.",
    )
}

fn max_personal(max: u8) -> Refused {
    let noun = if max == 1 {
        "personal name banner"
    } else {
        "personal name banners"
    };
    Refused::new(
        400,
        "MAX_PERSONAL_NAMEPLATES",
        &format!("You've reached the maximum of {max} {noun}."),
    )
}

/// A slot of the path: 0–9 in decimal, else `INVALID_FORM_BODY`.
fn slot_of(raw: &str) -> Result<u8, Refused> {
    raw.parse::<u8>()
        .ok()
        .filter(|slot| {
            *slot < PERSONAL_NAMEPLATES_CEILING && raw.bytes().all(|b| b.is_ascii_digit())
        })
        .ok_or_else(|| Refused::form("slot", "INVALID_FORMAT"))
}

/// `nameplate_flags` of a `PATCH /guilds/{g}` body, checked: an integer with no bit outside
/// `mask` (bit 0 alone without one, the legacy rule).
pub(crate) fn requested_flags(value: &Value, mask: Option<u32>) -> Result<u32, Refused> {
    let bits = value
        .as_u64()
        .and_then(|bits| u32::try_from(bits).ok())
        .filter(|bits| *bits <= 2_147_483_647)
        .ok_or_else(|| Refused::form("nameplate_flags", "INVALID_FORMAT"))?;
    if bits & !mask.unwrap_or(FLAGS_SUPPORTED) != 0 {
        return Err(Refused::form("nameplate_flags", "INVALID_FORMAT"));
    }
    Ok(bits)
}

/// `nameplate_flags_mask` of a `PATCH /guilds/{g}` body (flag banners), checked: 1, 4 or 5.
pub(crate) fn requested_mask(value: &Value) -> Result<u32, Refused> {
    value
        .as_u64()
        .and_then(|bits| u32::try_from(bits).ok())
        // Community tags (#1530) add bit 3 (8).
        .filter(|bits| [1, 4, 5, 8, 9, 12, 13].contains(bits))
        .ok_or_else(|| Refused::form("nameplate_flags_mask", "INVALID_FORMAT"))
}

/// The stored flags after a request for `requested`: the bits of `mask` (bit 0 alone without
/// one) from it, the others kept.
pub(crate) fn next_flags(stored: u32, requested: u32, mask: Option<u32>) -> u32 {
    let mask = mask.unwrap_or(FLAGS_SUPPORTED);
    (stored & !mask) | (requested & mask)
}

impl World {
    /// The picture of an upload or replace body, checked as a banner upload is.
    fn personal_picture(&self, mutable: &Mutable, body: &Value) -> Result<AssetHash, Refused> {
        let image = crate::cosmetics::checked_upload(body, mutable.cosmetics.upload_max_bytes())?;
        AssetHash::new(&image.hash).ok_or_else(|| Refused::form("image", "INVALID_IMAGE_FORMAT"))
    }

    fn list_personal(&self, user: Snowflake) -> Value {
        let mutable = self.lock();
        mutable
            .cosmetics
            .personal
            .list(user, mutable.cosmetics.upload_max_bytes())
    }

    /// `POST /users/@me/nameplates`.
    fn upload_personal(&self, user: Snowflake, body: &Value) -> Result<Written, Refused> {
        let mut mutable = self.lock();
        let personal = &mutable.cosmetics.personal;
        let max = personal.limit(user);
        if max == 0 {
            return Err(missing_permissions());
        }
        let Some(slot) = (0..max).find(|slot| {
            personal
                .slots
                .get(&(user, *slot))
                .is_none_or(|found| found.asset.is_none())
        }) else {
            return Err(max_personal(max));
        };
        let removing = personal.removing;
        let busy = personal
            .slots
            .get(&(user, slot))
            .and_then(|found| found.deleted_at)
            .is_some_and(|at| at.elapsed() < removing);
        if busy {
            return Ok(Written::Removing);
        }
        let asset = self.personal_picture(&mutable, body)?;
        if mutable.cosmetics.personal.encode_busy {
            return Ok(Written::EncoderBusy);
        }
        let personal = &mut mutable.cosmetics.personal;
        let id = personal.slot_id(user, slot);
        personal.slots.insert(
            (user, slot),
            Slot {
                id,
                asset: Some(asset.clone()),
                deleted_at: None,
            },
        );
        Ok(Written::Done(personal.json(slot, id, &asset)))
    }

    /// `PUT /users/@me/nameplates/{slot}`: a new picture, then a member update wherever it
    /// shows.
    fn replace_personal_slot(
        &self,
        user: Snowflake,
        slot: u8,
        body: &Value,
    ) -> Result<Written, Refused> {
        let (answer, events) = {
            let mut mutable = self.lock();
            let personal = &mutable.cosmetics.personal;
            if slot >= personal.limit(user) {
                return Err(missing_permissions());
            }
            let Some(found) = personal
                .slots
                .get(&(user, slot))
                .filter(|found| found.asset.is_some())
            else {
                return Err(unknown_nameplate());
            };
            let id = found.id;
            let asset = self.personal_picture(&mutable, body)?;
            if mutable.cosmetics.personal.encode_busy {
                return Ok(Written::EncoderBusy);
            }
            let events = self.set_personal_picture(&mut mutable, user, slot, Some(asset.clone()));
            (mutable.cosmetics.personal.json(slot, id, &asset), events)
        };
        self.send_personal_updates(events);
        Ok(Written::Done(answer))
    }

    /// Counts an upload or replace of `user` (see [`PersonalBanners::take_upload`]).
    fn take_personal_upload(&self, user: Snowflake) -> Result<(), Duration> {
        self.lock().cosmetics.personal.take_upload(user)
    }

    /// The scenario's `personal_replace` step: `user`'s `slot` gets `asset`.
    pub(crate) fn replace_personal(&self, user: Snowflake, slot: u8, asset: AssetHash) {
        let events = {
            let mut mutable = self.lock();
            if !mutable.cosmetics.personal.slots.contains_key(&(user, slot)) {
                return;
            }
            self.set_personal_picture(&mut mutable, user, slot, Some(asset))
        };
        self.send_personal_updates(events);
    }

    /// Sets the picture of `user`'s `slot` (`None`: deleted, taken off every wearer) and
    /// returns the member updates of every community where what shows changed.
    fn set_personal_picture(
        &self,
        mutable: &mut Mutable,
        user: Snowflake,
        slot: u8,
        asset: Option<AssetHash>,
    ) -> Vec<Value> {
        let Some(found) = mutable.cosmetics.personal.slots.get_mut(&(user, slot)) else {
            return Vec::new();
        };
        let id = found.id;
        let deleted = asset.is_none();
        found.asset = asset;
        found.deleted_at = deleted.then(Instant::now);
        let wearers = mutable.cosmetics.personal.wearers(id);
        let mut events = Vec::new();
        for (guild, wearer) in wearers {
            if deleted {
                mutable.cosmetics.personal.take_off(guild, wearer);
            }
            events.extend(self.refresh_shown(mutable, guild, wearer));
        }
        events
    }

    /// `DELETE /users/@me/nameplates/{slot}`.
    fn delete_personal(&self, user: Snowflake, slot: u8) -> Result<(), Refused> {
        let events = {
            let mut mutable = self.lock();
            let personal = &mutable.cosmetics.personal;
            // Being deleted still answers 204; emptied (or never used) is unknown.
            let empty = personal.slots.get(&(user, slot)).is_none_or(|found| {
                found.asset.is_none()
                    && found
                        .deleted_at
                        .is_none_or(|at| at.elapsed() >= personal.removing)
            });
            if empty {
                return Err(unknown_nameplate());
            }
            self.set_personal_picture(&mut mutable, user, slot, None)
        };
        self.send_personal_updates(events);
        Ok(())
    }

    /// `GET /guilds/{g}/members/@me/cosmetics`: the user's own choices there.
    fn my_choices(&self, user: Snowflake, guild: Snowflake) -> Result<Value, Refused> {
        let mutable = self.lock();
        if !self.cosmetics_member(&mutable, guild, user) {
            return Err(Refused::new(
                404,
                "UNKNOWN_GUILD",
                "Community wasn't found.",
            ));
        }
        let worn = mutable.cosmetics.worn.get(&(guild, user));
        let personal = mutable.cosmetics.personal.worn.get(&(guild, user)).copied();
        let flags = self.nameplate_flags(&mutable, guild);
        let shown = mutable
            .cosmetics
            .shown
            .get(&(guild, user))
            .and_then(|shown| shown.nameplate.as_ref())
            .is_some_and(|plate| plate.personal);
        let displayed = flags & HIDE_PERSONAL == 0 && (personal.is_none() || shown);
        let mut answer = json!({
            "nameplate_id": worn.and_then(|worn| worn.nameplate.as_ref()).map(|plate| plate.id),
            "personal_nameplate_id": personal,
            "name_font_id": worn.and_then(|worn| worn.name_font.as_ref()).map(|font| font.id),
            "personal_displayed": displayed,
        });
        // Flag banners: the user's own flag here and whether flags show here.
        if self.cosmetics.flags_advertised() {
            answer["flag"] = json!(worn.and_then(|worn| worn.flag));
            answer["flag_displayed"] = json!(flags & crate::cosmetics::HIDE_FLAGS == 0);
        }
        // Preset banners: the stored code (`null` for none, or one no longer listed) and
        // whether presets show for the user.
        if self.cosmetics.presets_advertised() {
            answer["preset"] = json!(
                worn.and_then(|worn| worn.preset)
                    .filter(crate::cosmetics::known_preset)
            );
            answer["preset_displayed"] = json!(mutable.cosmetics.may_wear_preset(user));
        }
        Ok(answer)
    }

    /// `guild`'s `nameplate_flags` changed (`PATCH /guilds/{g}`): every member there who chose
    /// a banner of their own gets a member update (the fork's `personal_display_changed` job).
    pub(crate) fn personal_display_changed(&self, guild: Snowflake) {
        if !self.cosmetics.personal_advertised() {
            return;
        }
        let events = {
            let mut mutable = self.lock();
            let mut users = mutable.cosmetics.personal.choosers_in(guild);
            // And every member wearing a flag there (flag banners: bit 2).
            users.extend(
                mutable
                    .cosmetics
                    .worn
                    .iter()
                    .filter(|((at, _), worn)| *at == guild && worn.flag.is_some())
                    .map(|((_, user), _)| *user),
            );
            users.sort();
            users.dedup();
            users
                .into_iter()
                .filter_map(|user| self.refresh_shown(&mut mutable, guild, user))
                .collect::<Vec<_>>()
        };
        self.send_personal_updates(events);
    }

    /// On a server with members' own banners, every guild object of `ready` carries its
    /// `nameplate_flags` as stored now (0 included).
    pub(crate) fn personal_ready_flags(&self, ready: &mut Value) {
        if !self.cosmetics.personal_advertised() {
            return;
        }
        let mutable = self.lock();
        for guild in ready
            .get_mut("guilds")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            let Some(id) = crate::chat::snowflake(&guild["id"]) else {
                continue;
            };
            if guild["properties"].is_object() {
                guild["properties"]["nameplate_flags"] = json!(self.nameplate_flags(&mutable, id));
            }
        }
    }

    fn send_personal_updates(&self, events: Vec<Value>) {
        for event in events {
            self.dispatch("GUILD_MEMBER_UPDATE", event);
        }
    }
}

/// The routes of members' own banners, served only by a server that has them.
pub(crate) fn routes() -> Router<Arc<World>> {
    Router::new()
        .route(
            "/api/v1/users/@me/nameplates",
            get(list_route).post(upload_route),
        )
        .route(
            "/api/v1/users/@me/nameplates/{slot}",
            put(replace_route).delete(delete_route),
        )
}

#[expect(
    clippy::result_large_err,
    reason = "the error is the HTTP response to send"
)]
fn caller(world: &World, headers: &HeaderMap) -> Result<Snowflake, Response> {
    let persona = authorize_persona(world, headers)?;
    Ok(world.persona(persona).user_id)
}

fn body(bytes: &Bytes) -> Result<Value, Refused> {
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return Ok(json!({}));
    }
    serde_json::from_slice(bytes)
        .map_err(|_| Refused::new(400, "INVALID_FORM_BODY", "Invalid Form Body"))
}

fn answer(result: Result<Value, Refused>) -> Response {
    match result {
        Ok(value) => axum::Json(value).into_response(),
        Err(refusal) => refused(refusal),
    }
}

/// 429 `RATE_LIMITED` past the upload limit, the wait in whole seconds (at least one).
fn rate_limited(wait: Duration) -> Response {
    let seconds = wait.as_secs() + u64::from(wait.subsec_nanos() > 0);
    let seconds = seconds.max(1);
    (
        StatusCode::TOO_MANY_REQUESTS,
        [(RETRY_AFTER, seconds.to_string())],
        axum::Json(json!({
            "code": "RATE_LIMITED",
            "message": "You are being rate limited.",
            "retry_after": seconds,
            "global": false,
        })),
    )
        .into_response()
}

/// 503 `SERVICE_UNAVAILABLE` with `Retry-After`: the encode queue is full.
fn encoder_busy() -> Response {
    let mut response = refused(Refused::new(
        503,
        "SERVICE_UNAVAILABLE",
        "Service unavailable.",
    ));
    response
        .headers_mut()
        .insert(RETRY_AFTER, ENCODE_RETRY_AFTER_S.into());
    response
}

/// 503 `SERVICE_UNAVAILABLE` with `Retry-After`.
fn busy() -> Response {
    let mut response = refused(Refused::new(
        503,
        "SERVICE_UNAVAILABLE",
        "Your old banner is still being removed. Try again in a moment.",
    ));
    response
        .headers_mut()
        .insert(RETRY_AFTER, BUSY_RETRY_AFTER_S.into());
    response
}

async fn list_route(State(world): State<Arc<World>>, headers: HeaderMap) -> Response {
    match caller(&world, &headers) {
        Ok(user) => axum::Json(world.list_personal(user)).into_response(),
        Err(response) => response,
    }
}

async fn upload_route(
    State(world): State<Arc<World>>,
    headers: HeaderMap,
    bytes: Bytes,
) -> Response {
    let user = match caller(&world, &headers) {
        Ok(user) => user,
        Err(response) => return response,
    };
    if let Err(wait) = world.take_personal_upload(user) {
        return rate_limited(wait);
    }
    match body(&bytes).and_then(|body| world.upload_personal(user, &body)) {
        Ok(written) => written.into_response(),
        Err(refusal) => refused(refusal),
    }
}

async fn replace_route(
    State(world): State<Arc<World>>,
    UrlPath(slot): UrlPath<String>,
    headers: HeaderMap,
    bytes: Bytes,
) -> Response {
    let user = match caller(&world, &headers) {
        Ok(user) => user,
        Err(response) => return response,
    };
    if let Err(wait) = world.take_personal_upload(user) {
        return rate_limited(wait);
    }
    match slot_of(&slot).and_then(|slot| {
        let body = body(&bytes)?;
        world.replace_personal_slot(user, slot, &body)
    }) {
        Ok(written) => written.into_response(),
        Err(refusal) => refused(refusal),
    }
}

async fn delete_route(
    State(world): State<Arc<World>>,
    UrlPath(slot): UrlPath<String>,
    headers: HeaderMap,
) -> Response {
    let user = match caller(&world, &headers) {
        Ok(user) => user,
        Err(response) => return response,
    };
    match slot_of(&slot).and_then(|slot| world.delete_personal(user, slot)) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(refusal) => refused(refusal),
    }
}

/// `GET /guilds/{g}/members/@me/cosmetics`; an unknown route on a server without members' own
/// banners.
pub(crate) async fn my_guild_cosmetics(
    State(world): State<Arc<World>>,
    UrlPath(guild): UrlPath<String>,
    headers: HeaderMap,
) -> Response {
    if !world.cosmetics.personal_advertised() {
        return crate::http::unknown_route().await;
    }
    let user = match caller(&world, &headers) {
        Ok(user) => user,
        Err(response) => return response,
    };
    answer(
        guild
            .parse::<Snowflake>()
            .map_err(|_| Refused::new(404, "UNKNOWN_GUILD", "Community wasn't found."))
            .and_then(|guild| world.my_choices(user, guild)),
    )
}
