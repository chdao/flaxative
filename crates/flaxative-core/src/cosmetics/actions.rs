//! What the user does with member cosmetics (Member cosmetics plan, Task 21; spec §5.4,
//! §5.6, §5.8, §6.3): save the picker's choice in one community or in all of them, upload,
//! rename and delete a community's banners, reset a member's banner and font, and block
//! banners from other communities.
//!
//! Every action waits for the capability ([`App::cosmetics_supported`](crate::App::cosmetics_supported))
//! and for the permission [`permissions`](super::permissions) names; without them nothing is
//! sent. Each request's outcome is kept where the UI reads it:
//!
//! - the picker's save and "Use in all communities": [`Cosmetics::picker`] (a
//!   [`PickerOutcome`]), [`Cosmetics::picker_saving`] and, for the second,
//!   [`Cosmetics::everywhere`] (an [`EverywhereResult`]);
//! - the Banners tab's upload, rename and delete: [`Cosmetics::banners_error`] (a refused
//!   upload is checked before it is sent: the name, the format and the size);
//! - the reset and the blocklist: [`Cosmetics::moderation_error`].
//!
//! Both refusals are kept by community, so one in a community never shows in another; they
//! are forgotten by `UserAction::DismissCosmeticsErrors` (the Banners tab's Cancel), when
//! the community's settings open or one of their tabs is selected, and when it is left. The
//! blocklists known, by
//!   community, in [`Cosmetics::blocklists`] as last heard from the server (fetched when
//!   community settings open for a community the user may block banners in, and before
//!   "Block this banner here" when not known). A block adds to the list last sent while a
//!   save is on its way, else to that one; a failed save leaves the list heard as it was.
//!
//! A refusal becomes a [`CosmeticsError`]: `NAMEPLATE_BLOCKED_IN_GUILD` is
//! [`CosmeticsError::Blocked`] ("the community blocks it"), `UNKNOWN_NAMEPLATE` and
//! `UNKNOWN_COSMETIC_FONT` are [`CosmeticsError::Unknown`], a 429 is
//! [`CosmeticsError::RateLimited`] (with the server's wait and the moment of the refusal),
//! anything else [`CosmeticsError::Other`] with the
//! server's message.
//!
//! Each write's answer names its effect ([`ApiResult`]'s `id`), so an answer frees exactly its
//! own write and a failure its own, in whatever order they come (whole-branch review); the
//! blocklist fetch's answer carries its effect id too, and is dropped when a save sent after it
//! was answered first.
//!
//! The answers change nothing else: the member cache follows `GUILD_MEMBER_UPDATE` and a
//! community's banners `GUILD_NAMEPLATES_UPDATE`, as the server sends them after each write;
//! a banner answer only keeps an already loaded list in step until the event comes.

use std::collections::HashMap;
use std::time::Duration;

use flaxative_i18n::{msg, t, tf};
use fluxer_proto::models::{
    CatalogueLimits, NAMEPLATE_NAME_MAX, NAMEPLATE_NAME_MIN, Nameplate, NameplateBlocklist,
    ResetCosmetics, SetCosmetics,
};
use fluxer_proto::{Snowflake, Timestamp};

use super::permissions::Who;
use super::{Cosmetics, CosmeticsCtx, GUILD_LIST_MAX, GuildNameplates};
use crate::admin::AdminAction;
use crate::channel_create::UNEXPECTED_ERROR;
use crate::chat::dms::{INVALID_IMAGE_MESSAGE, file_size};
use crate::chat::port::FileRef;
use crate::effect::{ApiRequest, Effects};
use crate::error::CoreError;
use crate::event::{ApiResult, CoreEvent, UserAction};
use crate::ids::EffectId;

/// The media types a banner upload may have (spec §5.2: PNG, APNG, JPEG, WebP, GIF; AVIF,
/// HEIC, JXL and SVG are refused).
pub const NAMEPLATE_UPLOAD_TYPES: [&str; 5] = [
    "image/png",
    "image/apng",
    "image/jpeg",
    "image/webp",
    "image/gif",
];

/// The refusal of a banner name outside 2–32 characters, before anything is sent.
pub const NAMEPLATE_NAME_LENGTH: &str = msg!("The name must be between 2 and 32 characters.");

/// What the picker's last save came to: "Save" or "Use in all communities".
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PickerOutcome {
    /// The server took the last save.
    pub saved: bool,
    /// Why the last save was refused.
    pub error: Option<CosmeticsError>,
    /// The last save carried a flag and was refused with `MISSING_PERMISSIONS` (flag banners
    /// off for the user, or the trait): the picker offers to save without the flag.
    pub flag_refused: bool,
    /// The last save set a built-in banner and was refused with `MISSING_PERMISSIONS` (preset
    /// banners off for the user): the picker offers to save without it ("Built-in banners
    /// aren't available to you here."). A refusal of a save setting a preset is the preset's,
    /// not the flag's (clearing a flag is always allowed).
    pub preset_refused: bool,
}

/// Why a cosmetics write was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CosmeticsError {
    /// The community blocks the banner (`NAMEPLATE_BLOCKED_IN_GUILD`): the save error says
    /// so (spec §5.8).
    Blocked,
    /// The banner or font is gone, or may not be worn here (`UNKNOWN_NAMEPLATE`,
    /// `UNKNOWN_COSMETIC_FONT`; a non-member asking for a community's banner gets the same).
    Unknown,
    /// Too many writes (429; the server's limits, set on its admin page): how long the server
    /// asked to wait (`Retry-After`, else the body's `retry_after`; `None` when it named
    /// none) and when it refused, so the time left is counted from the refusal
    /// ([`CosmeticsError::retry_in`]).
    RateLimited {
        retry_after: Option<Duration>,
        refused_at: Timestamp,
    },
    /// Anything else, with the text to show: the server's message, or the store's own
    /// refusal of an upload.
    Other(String),
    /// Every slot the user's limit gives holds a banner (`MAX_PERSONAL_NAMEPLATES`, personal
    /// name banners spec §8.1).
    MaxPersonal,
    /// A 503 with `Retry-After` on a personal banner request: the user's old banner is still
    /// being removed, or the server is busy converting banners ("Your old banner is still
    /// being removed. Try again in a moment.", [`PERSONAL_BUSY`](super::personal::PERSONAL_BUSY)).
    /// How long the server asked to wait and when it refused, as for
    /// [`RateLimited`](Self::RateLimited).
    Busy {
        retry_after: Duration,
        refused_at: Timestamp,
    },
}

/// The most characters of a server's error message [`CosmeticsError::Other`] keeps.
pub const SERVER_MESSAGE_MAX: usize = 200;

impl CosmeticsError {
    /// A failed request as the UI shows it; `now` is when it was refused.
    #[must_use]
    pub fn from_failure(error: &CoreError, now: Timestamp) -> Self {
        match error {
            CoreError::Http {
                code: Some(code), ..
            } if code == "NAMEPLATE_BLOCKED_IN_GUILD" => Self::Blocked,
            CoreError::Http {
                code: Some(code), ..
            } if code == "UNKNOWN_NAMEPLATE" || code == "UNKNOWN_COSMETIC_FONT" => Self::Unknown,
            CoreError::Http {
                code: Some(code), ..
            } if code == "MAX_PERSONAL_NAMEPLATES" => Self::MaxPersonal,
            // Only the personal banner requests report a busy 503 this way.
            CoreError::Unavailable { retry_after, .. } => Self::Busy {
                retry_after: *retry_after,
                refused_at: now,
            },
            // No wait (`fluxer-api` reads one second when the server names none, so this
            // is a server that said 0): none known.
            CoreError::RateLimited { retry_after } => Self::RateLimited {
                retry_after: (!retry_after.is_zero()).then_some(*retry_after),
                refused_at: now,
            },
            CoreError::Http { message, .. } => {
                // A hostile server's text: capped, without control or bidi characters
                // (cosmetics re-check, finding 7).
                let message = fluxer_proto::models::server_text(message, SERVER_MESSAGE_MAX);
                if message.trim().is_empty() {
                    Self::Other(UNEXPECTED_ERROR.to_owned())
                } else {
                    Self::Other(message)
                }
            }
            _ => Self::Other(UNEXPECTED_ERROR.to_owned()),
        }
    }
}

impl CosmeticsError {
    /// The wait a 429 (or a busy 503) left at `now`: what it asked for less the time since
    /// the refusal, never below nothing; `None` for another refusal, and for a 429 that named
    /// no wait.
    #[must_use]
    pub fn retry_in(&self, now: Timestamp) -> Option<Duration> {
        let (wait, refused_at) = match self {
            Self::RateLimited {
                retry_after: Some(wait),
                refused_at,
            }
            | Self::Busy {
                retry_after: wait,
                refused_at,
            } => (wait, refused_at),
            _ => return None,
        };
        let since = now.unix_millis().saturating_sub(refused_at.unix_millis());
        let since = Duration::from_millis(u64::try_from(since).unwrap_or(0));
        Some(wait.saturating_sub(since))
    }
}

/// "Use in all communities", as the server took it: how many communities the choice goes
/// to and how many were skipped because they block the banner (plan Decision 7).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EverywhereResult {
    pub applied: u32,
    pub skipped: u32,
    /// Of `applied`, how many do not show members' own banners (`hidden_count`; 0 unless a
    /// personal banner was chosen, and on a server without them).
    pub hidden: u32,
}

/// A write on its way, by what its answer or failure changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Write {
    Save(Snowflake),
    Everywhere,
    Upload(Snowflake),
    Rename(Snowflake),
    Delete(Snowflake),
    /// A member's reset, by community and member: the member menu has no busy gate.
    Reset(Snowflake, Snowflake),
    FetchBlocklist(Snowflake),
    SaveBlocklist(Snowflake),
    /// The user's own banner: an upload, a replace or a delete of a slot
    /// ([`personal`](super::personal)).
    PersonalUpload,
    PersonalReplace(u8),
    PersonalDelete(u8),
}

impl Cosmetics {
    /// Whether the picker's save (or "Use in all communities") is on its way.
    #[must_use]
    pub fn picker_saving(&self) -> bool {
        self.writes
            .values()
            .any(|write| matches!(write, Write::Save(_) | Write::Everywhere))
    }

    /// How many `UserAction::UploadNameplate` this store has taken, whether it sent, refused or
    /// ignored them. The Banners tab notes it when it sends one: a snapshot that has not
    /// counted that upload yet was published before the store took it, and closes or
    /// reopens nothing (review of PR #1487).
    #[must_use]
    pub fn banner_uploads(&self) -> u64 {
        self.banner_uploads
    }

    /// [`Cosmetics::banner_uploads`] for `UserAction::RenameNameplate`.
    #[must_use]
    pub fn banner_renames(&self) -> u64 {
        self.banner_renames
    }

    /// Why the last upload, rename or delete on the Banners tab of `guild` was refused, until
    /// the next one, `UserAction::DismissCosmeticsErrors { guild }`, or the community's
    /// settings opening or selecting a tab. Never another community's.
    #[must_use]
    pub fn banners_error(&self, guild: Snowflake) -> Option<&CosmeticsError> {
        self.banners_errors.get(&guild)
    }

    /// Why the last reset or blocklist change in `guild` was refused, until the next one, as
    /// [`Cosmetics::banners_error`]. Never another community's.
    #[must_use]
    pub fn moderation_error(&self, guild: Snowflake) -> Option<&CosmeticsError> {
        self.moderation_errors.get(&guild)
    }

    /// Forgets the refusals shown for `guild`.
    fn dismiss_errors(&mut self, guild: Snowflake) {
        self.banners_errors.remove(&guild);
        self.moderation_errors.remove(&guild);
    }

    /// Whether a write of the Banners tab of `guild` is on its way.
    #[must_use]
    pub fn banners_busy(&self, guild: Snowflake) -> bool {
        self.writes.values().any(|write| {
            matches!(write, Write::Upload(g) | Write::Rename(g) | Write::Delete(g) if *g == guild)
        })
    }

    /// The actions, answers and failures of this module. The capability was checked.
    pub(crate) fn reduce_actions(
        &mut self,
        event: &CoreEvent,
        ctx: &CosmeticsCtx<'_>,
        effects: &mut Effects<'_>,
    ) {
        let who = Who {
            guilds: ctx.guilds,
            supported: ctx.supported,
            me: ctx.me,
        };
        match event {
            CoreEvent::User(action) => {
                self.on_action(action, who, ctx.settings_guild, ctx.flags_live, effects);
            }
            CoreEvent::Api(result) => self.on_answer(result, ctx, effects),
            CoreEvent::EffectFailed { id, error } => {
                self.on_failure(*id, error, ctx.shown_clock.now());
            }
            CoreEvent::Gateway(fluxer_proto::GatewayEvent::Ready(_)) => {
                // Another session's lists: asked again when needed. A list still being
                // saved stays the base of the next block, so that block keeps what was sent.
                self.blocklists.clear();
                let writes = &self.writes;
                self.blocklists_sent.retain(|guild, _| {
                    writes
                        .values()
                        .any(|write| *write == Write::SaveBlocklist(*guild))
                });
            }
            CoreEvent::Gateway(fluxer_proto::GatewayEvent::GuildDelete {
                id,
                unavailable: false,
            }) => {
                self.blocklists.remove(id);
                self.blocklists_sent.remove(id);
                self.blocklist_saved_at.remove(id);
                self.blocks_waiting.remove(id);
                self.dismiss_errors(*id);
            }
            _ => {}
        }
    }

    fn on_action(
        &mut self,
        action: &UserAction,
        who: Who<'_>,
        settings_guild: Option<Snowflake>,
        flags_live: bool,
        effects: &mut Effects<'_>,
    ) {
        match action {
            UserAction::SaveCosmetics { guild, choice } => {
                if !who.guilds.by_id.contains_key(guild) || keeps_everything(choice) {
                    return;
                }
                self.picker = PickerOutcome::default();
                let id = effects.api(ApiRequest::SetMemberCosmetics {
                    guild_id: *guild,
                    choice: *choice,
                });
                self.writes.insert(id, Write::Save(*guild));
                if !choice.flag.is_keep() {
                    self.flag_writes.insert(id);
                }
                if matches!(choice.preset, fluxer_proto::models::Patch::Set(_)) {
                    self.preset_writes.insert(id);
                }
            }
            UserAction::CosmeticsEverywhere(choice) => {
                if keeps_everything(choice) {
                    return;
                }
                self.picker = PickerOutcome::default();
                self.everywhere = None;
                let id = effects.api(ApiRequest::SetCosmeticsEverywhere(*choice));
                self.writes.insert(id, Write::Everywhere);
                if !choice.flag.is_keep() {
                    self.flag_writes.insert(id);
                }
                if matches!(choice.preset, fluxer_proto::models::Patch::Set(_)) {
                    self.preset_writes.insert(id);
                }
            }
            UserAction::UploadNameplate { guild, name, file } => {
                self.banner_uploads = self.banner_uploads.wrapping_add(1);
                if !who.can_upload(*guild) {
                    return;
                }
                let limit = self
                    .catalogue
                    .loaded()
                    .map_or(CatalogueLimits::DEFAULT_UPLOAD_MAX_BYTES, |catalogue| {
                        catalogue.limits.upload_max_bytes
                    });
                let Some(name) = checked_name(name) else {
                    self.banners_errors.insert(
                        *guild,
                        CosmeticsError::Other(t(NAMEPLATE_NAME_LENGTH).to_owned()),
                    );
                    return;
                };
                if let Some(refusal) = refuse_image(file, limit) {
                    self.banners_errors
                        .insert(*guild, CosmeticsError::Other(refusal));
                    return;
                }
                self.banners_errors.remove(guild);
                let id = effects.api(ApiRequest::CreateNameplate {
                    guild_id: *guild,
                    name,
                    image: file.clone(),
                });
                self.writes.insert(id, Write::Upload(*guild));
            }
            UserAction::RenameNameplate { guild, id, name } => {
                self.banner_renames = self.banner_renames.wrapping_add(1);
                if !self.may_edit(who, *guild, *id) {
                    return;
                }
                let Some(name) = checked_name(name) else {
                    self.banners_errors.insert(
                        *guild,
                        CosmeticsError::Other(t(NAMEPLATE_NAME_LENGTH).to_owned()),
                    );
                    return;
                };
                self.banners_errors.remove(guild);
                let effect = effects.api(ApiRequest::RenameNameplate {
                    guild_id: *guild,
                    nameplate_id: *id,
                    name,
                });
                self.writes.insert(effect, Write::Rename(*guild));
            }
            UserAction::DeleteNameplate { guild, id } => {
                if !self.may_edit(who, *guild, *id) {
                    return;
                }
                self.banners_errors.remove(guild);
                let effect = effects.api(ApiRequest::DeleteNameplate {
                    guild_id: *guild,
                    nameplate_id: *id,
                });
                self.writes.insert(effect, Write::Delete(*guild));
            }
            UserAction::ResetMemberCosmetics { guild, user } => {
                if !who.can_reset(*guild) {
                    return;
                }
                self.moderation_errors.remove(guild);
                let id = effects.api(ApiRequest::ResetMemberCosmetics {
                    guild_id: *guild,
                    user_id: *user,
                    // The flag goes with them on a server with flag banners (#1528): the
                    // reset takes off what the row shows.
                    reset: ResetCosmetics {
                        nameplate: true,
                        name_font: true,
                        personal_nameplate: false,
                        flag: flags_live,
                    },
                });
                self.writes.insert(id, Write::Reset(*guild, *user));
            }
            UserAction::BlockNameplateHere { guild, nameplate } => {
                if !who.can_block(*guild) {
                    return;
                }
                self.moderation_errors.remove(guild);
                if let Some(list) = self.blocklist_base(*guild) {
                    if list.contains(nameplate) {
                        return;
                    }
                    let mut ids = list.clone();
                    ids.push(*nameplate);
                    self.save_blocklist(*guild, ids, effects);
                } else {
                    let waiting = self.blocks_waiting.entry(*guild).or_default();
                    if !waiting.contains(nameplate) {
                        waiting.push(*nameplate);
                    }
                    self.fetch_blocklist(*guild, effects);
                }
            }
            UserAction::SetNameplateBlocklist { guild, ids } => {
                if !who.can_block(*guild) {
                    return;
                }
                self.moderation_errors.remove(guild);
                // The whole list replaces anything still waiting for the fetch.
                self.blocks_waiting.remove(guild);
                self.save_blocklist(*guild, ids.clone(), effects);
            }
            // The settings open: their pages start without an old refusal, and "Banners from
            // other communities" (Moderation) shows the list.
            UserAction::Admin(AdminAction::OpenGuildSettings { guild_id, .. }) => {
                self.dismiss_errors(*guild_id);
                if who.can_block(*guild_id) && !self.blocklists.contains_key(guild_id) {
                    self.fetch_blocklist(*guild_id, effects);
                }
            }
            UserAction::Admin(AdminAction::SelectTab(_)) => {
                if let Some(guild) = settings_guild {
                    self.dismiss_errors(guild);
                }
            }
            UserAction::DismissCosmeticsErrors { guild } => self.dismiss_errors(*guild),
            _ => {}
        }
    }

    fn on_answer(&mut self, result: &ApiResult, ctx: &CosmeticsCtx<'_>, effects: &mut Effects<'_>) {
        match result {
            // Only the answer of a write the store sent says "saved" (cosmetics re-check,
            // nit 9: not one for an id it forgot, after a log-out).
            ApiResult::MemberCosmeticsSaved { id, .. } => {
                if self.writes.remove(id).is_some() {
                    self.flag_writes.remove(id);
                    self.preset_writes.remove(id);
                    self.picker = PickerOutcome {
                        saved: true,
                        ..PickerOutcome::default()
                    };
                }
            }
            ApiResult::CosmeticsEverywhere { id, accepted } => {
                if self.writes.remove(id).is_none() {
                    return;
                }
                self.flag_writes.remove(id);
                self.preset_writes.remove(id);
                self.picker = PickerOutcome {
                    saved: true,
                    ..PickerOutcome::default()
                };
                self.everywhere = Some(EverywhereResult {
                    applied: accepted.guild_count,
                    skipped: accepted.skipped_count,
                    hidden: accepted.hidden_count,
                });
            }
            ApiResult::NameplateCreated {
                id,
                guild_id,
                nameplate,
            } => {
                self.writes.remove(id);
                if nameplate.guild_id == Some(*guild_id)
                    && let Some(GuildNameplates::Loaded(list)) = self.guild_lists.get_mut(guild_id)
                    && list.len() < GUILD_LIST_MAX
                    && !list.iter().any(|known| known.id == nameplate.id)
                {
                    list.push(Nameplate::clone(nameplate));
                }
            }
            ApiResult::NameplateRenamed {
                id,
                guild_id,
                nameplate,
            } => {
                self.writes.remove(id);
                if let Some(GuildNameplates::Loaded(list)) = self.guild_lists.get_mut(guild_id)
                    && let Some(known) = list.iter_mut().find(|known| known.id == nameplate.id)
                {
                    known.name.clone_from(&nameplate.name);
                }
            }
            ApiResult::NameplateDeleted {
                id,
                guild_id,
                nameplate_id,
            } => {
                self.writes.remove(id);
                if let Some(GuildNameplates::Loaded(list)) = self.guild_lists.get_mut(guild_id) {
                    list.retain(|known| known.id != *nameplate_id);
                }
            }
            ApiResult::MemberCosmeticsReset { id, .. } => {
                self.writes.remove(id);
            }
            ApiResult::NameplateBlocklist {
                id,
                guild_id,
                nameplate_ids,
            } => {
                self.writes.remove(id);
                if !ctx.guilds.by_id.contains_key(guild_id) {
                    self.blocks_waiting.remove(guild_id);
                    return;
                }
                // Sent before a save that was answered since: that answer's list is newer
                // (the server may have answered this one before or after the save).
                if self
                    .blocklist_saved_at
                    .get(guild_id)
                    .is_some_and(|saved| saved > id)
                {
                    let ids = self.blocklist_base(*guild_id).cloned().unwrap_or_default();
                    self.send_waiting(*guild_id, ids, effects);
                    return;
                }
                let heard = bounded(nameplate_ids);
                // A save sent meanwhile is newer than this list: its answer replaces the one
                // heard, and a waiting block adds to what it sent.
                let ids = if self.pending(Write::SaveBlocklist(*guild_id)) {
                    self.blocklists.entry(*guild_id).or_insert(heard.clone());
                    self.blocklist_base(*guild_id).cloned().unwrap_or(heard)
                } else {
                    self.blocklists.insert(*guild_id, heard.clone());
                    heard
                };
                self.send_waiting(*guild_id, ids, effects);
            }
            ApiResult::NameplateBlocklistSaved {
                id,
                guild_id,
                nameplate_ids,
            } => {
                self.writes.remove(id);
                if !self.pending(Write::SaveBlocklist(*guild_id)) {
                    self.blocklists_sent.remove(guild_id);
                }
                if !ctx.guilds.by_id.contains_key(guild_id) {
                    return;
                }
                let saved = self.blocklist_saved_at.entry(*guild_id).or_insert(*id);
                *saved = (*saved).max(*id);
                self.blocklists.insert(*guild_id, bounded(nameplate_ids));
                // A block that waited for the list goes out on the one the server holds.
                let ids = self.blocklist_base(*guild_id).cloned().unwrap_or_default();
                self.send_waiting(*guild_id, ids, effects);
            }
            _ => {}
        }
    }

    fn on_failure(&mut self, id: EffectId, error: &CoreError, now: Timestamp) {
        let Some(write) = self.writes.remove(&id) else {
            return;
        };
        let carried_flag = self.flag_writes.remove(&id);
        let carried_preset = self.preset_writes.remove(&id);
        let forbidden = matches!(
            error,
            CoreError::Http { code: Some(code), .. } if code == "MISSING_PERMISSIONS"
        );
        let error = CosmeticsError::from_failure(error, now);
        match write {
            Write::Save(_) | Write::Everywhere => {
                self.picker = PickerOutcome {
                    saved: false,
                    error: Some(error),
                    flag_refused: carried_flag && forbidden && !carried_preset,
                    preset_refused: carried_preset && forbidden,
                };
            }
            Write::Upload(guild) | Write::Rename(guild) | Write::Delete(guild) => {
                self.banners_errors.insert(guild, error);
            }
            Write::PersonalUpload | Write::PersonalReplace(_) | Write::PersonalDelete(_) => {
                self.personal_error = Some(error);
            }
            Write::Reset(guild, _) => {
                self.moderation_errors.insert(guild, error);
            }
            Write::FetchBlocklist(guild) => {
                // Only a block waiting for the list says so; a list fetched for the
                // settings page is asked again when they next open.
                if self.blocks_waiting.remove(&guild).is_some() {
                    self.moderation_errors.insert(guild, error);
                }
            }
            Write::SaveBlocklist(guild) => {
                // The list heard last stays; the next block builds on it, or on what a later
                // save still on its way sent.
                if !self.pending(Write::SaveBlocklist(guild)) {
                    self.blocklists_sent.remove(&guild);
                }
                self.moderation_errors.insert(guild, error);
            }
        }
    }

    /// Whether the user may rename or delete banner `id` of `guild`: by the banner when its
    /// list is loaded, else only with `MANAGE_EXPRESSIONS` (the creator is not known).
    fn may_edit(&self, who: Who<'_>, guild: Snowflake, id: Snowflake) -> bool {
        let listed = self
            .guild_lists
            .get(&guild)
            .and_then(GuildNameplates::nameplates)
            .and_then(|list| list.iter().find(|plate| plate.id == id));
        match listed {
            Some(plate) => who.can_edit(guild, plate),
            None => who.can_manage_expressions(guild),
        }
    }

    /// Asks for `guild`'s blocklist unless that is on its way.
    fn fetch_blocklist(&mut self, guild: Snowflake, effects: &mut Effects<'_>) {
        if self.pending(Write::FetchBlocklist(guild)) {
            return;
        }
        let id = effects.api(ApiRequest::NameplateBlocklist(guild));
        self.writes.insert(id, Write::FetchBlocklist(guild));
    }

    /// The list the next block of `guild` adds to, and the next "Remove" takes from: the one
    /// last sent while a save is on its way, else the one last heard ([`Cosmetics::blocklists`]).
    #[must_use]
    pub fn blocklist_base(&self, guild: Snowflake) -> Option<&Vec<Snowflake>> {
        self.blocklists_sent
            .get(&guild)
            .or_else(|| self.blocklists.get(&guild))
    }

    /// Adds the blocks waiting for `guild`'s list to `ids` and saves it when that changes it.
    fn send_waiting(
        &mut self,
        guild: Snowflake,
        mut ids: Vec<Snowflake>,
        effects: &mut Effects<'_>,
    ) {
        let Some(waiting) = self.blocks_waiting.remove(&guild) else {
            return;
        };
        let before = ids.len();
        for id in waiting {
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
        if ids.len() != before {
            self.save_blocklist(guild, ids, effects);
        }
    }

    /// Saves `ids` as `guild`'s whole blocklist, each once, in order. The list sent is kept
    /// until the answer, so a second block before it adds to it; [`Cosmetics::blocklists`]
    /// changes only with the answer.
    fn save_blocklist(&mut self, guild: Snowflake, ids: Vec<Snowflake>, effects: &mut Effects<'_>) {
        let mut unique: Vec<Snowflake> = Vec::with_capacity(ids.len());
        for id in ids {
            if !unique.contains(&id) {
                unique.push(id);
            }
        }
        self.blocklists_sent.insert(guild, unique.clone());
        let id = effects.api(ApiRequest::SetNameplateBlocklist {
            guild_id: guild,
            nameplate_ids: unique,
        });
        self.writes.insert(id, Write::SaveBlocklist(guild));
    }

    fn pending(&self, write: Write) -> bool {
        self.writes.values().any(|known| *known == write)
    }
}

/// A choice that changes nothing: nothing is sent. A personal banner or flag choice is a
/// change (it leaves only under its live capability: `App::run` strips it otherwise).
fn keeps_everything(choice: &SetCosmetics) -> bool {
    choice.changes_nothing()
}

/// The banner name as sent: trimmed, 2–32 characters.
fn checked_name(name: &str) -> Option<String> {
    let name = name.trim();
    (NAMEPLATE_NAME_MIN..=NAMEPLATE_NAME_MAX)
        .contains(&name.chars().count())
        .then(|| name.to_owned())
}

/// Why a picked banner image cannot be sent, if it cannot.
pub(super) fn refuse_image(file: &FileRef, limit: u64) -> Option<String> {
    let content_type = file.content_type.to_ascii_lowercase();
    if !NAMEPLATE_UPLOAD_TYPES.contains(&content_type.as_str()) {
        return Some(t(INVALID_IMAGE_MESSAGE).to_owned());
    }
    (file.size > limit).then(|| {
        tf!(
            "Banner file is too large. Choose a file smaller than {0}.",
            0 = file_size(limit)
        )
    })
}

/// A blocklist as kept: its first [`NameplateBlocklist::MAX_IDS`] ids.
fn bounded(ids: &[Snowflake]) -> Vec<Snowflake> {
    ids.iter()
        .take(NameplateBlocklist::MAX_IDS)
        .copied()
        .collect()
}

/// The write kinds are kept per account, by effect id.
pub(crate) type Writes = HashMap<EffectId, Write>;
