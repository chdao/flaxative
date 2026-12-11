//! The member menu's cosmetics rows (Member cosmetics plan Task 32; UI review findings 5
//! and 6): "Block this banner here" ("Block this member's banner here" for a member's own
//! banner, personal name banners Task 9) and "Reset banner and font" ask first, with the generic
//! confirm (`message_actions::confirm`, as "Delete" does in the Banners tab), since neither
//! can be undone: unblocking a banner does not give it back to those who wore it, and a reset
//! takes another member's banner and font off. Once confirmed, the action goes to the store,
//! and its result shows as the menus' toast on the main screen ([`follow`]): done, or refused
//! with the reason the server gave.
//!
//! The store keeps the outcome of these writes in `Cosmetics::moderation_error`
//! ([`moderation_error`]); a block is done once the community's blocklist holds the banner,
//! a reset once the member wears nothing there (the server's `GUILD_MEMBER_UPDATE`).

use flaxative_core::cosmetics::CosmeticsError;
use flaxative_core::menus::user::{
    BLOCK_NAMEPLATE_HERE, BLOCK_PERSONAL_NAMEPLATE_HERE, RESET_MEMBER_COSMETICS,
};
use flaxative_core::{App, UserAction};
use flaxative_i18n::{msg, t, tf};
use fluxer_proto::Snowflake;

use crate::screens::main::message_actions::confirm::{ConfirmModel, Kind};

/// "Block this banner here"'s confirm: its question and its button.
pub const BLOCK_CONFIRM_BODY: &str = msg!(
    "Block this banner in this community? Everyone wearing it here loses it, and unblocking it later does not give it back."
);
pub const BLOCK_CONFIRM_BUTTON: &str = msg!("Block banner");
/// The question of "Block this member's banner here", a member's own banner (personal name
/// banners spec §8.3, word for word): the block holds the banner's id, so it holds through
/// any picture its owner uploads in its place.
pub const BLOCK_PERSONAL_CONFIRM_BODY: &str =
    msg!("Their own banner is blocked here, and so is any picture they upload in its place.");
/// "Reset banner and font"'s confirm.
pub const RESET_CONFIRM_BODY: &str = msg!(
    "Take this member's banner and name font off in this community? They can choose them again."
);
pub const RESET_CONFIRM_BUTTON: &str = msg!("Reset");

/// The longest banner or member name a confirm quotes, in characters.
const CONFIRM_NAME_MAX: usize = 64;

/// A name for a confirm: a server's or a member's text, without control or bidi characters
/// and capped; `None` when nothing printable is left.
fn confirm_name(name: Option<&str>) -> Option<String> {
    let name = fluxer_proto::models::server_text(name?, CONFIRM_NAME_MAX);
    (!name.trim().is_empty()).then_some(name)
}

/// "Block this banner here"'s question, naming the banner when its name is known
/// (cosmetics re-check, nit 9), else [`BLOCK_CONFIRM_BODY`].
#[must_use]
pub fn block_confirm_body(banner: Option<&str>) -> String {
    match confirm_name(banner) {
        Some(banner) => tf!(
            msg!(
                "Block the banner \u{201c}{banner}\u{201d} in this community? Everyone wearing it here loses it, and unblocking it later does not give it back."
            ),
            banner = banner
        ),
        None => t(BLOCK_CONFIRM_BODY).to_owned(),
    }
}

/// "Reset banner and font"'s question, naming the member (cosmetics re-check, nit 9), else
/// [`RESET_CONFIRM_BODY`].
#[must_use]
pub fn reset_confirm_body(member: Option<&str>) -> String {
    match confirm_name(member) {
        Some(member) => tf!(
            msg!(
                "Take {member}'s banner and name font off in this community? They can choose them again."
            ),
            member = member
        ),
        None => t(RESET_CONFIRM_BODY).to_owned(),
    }
}
/// The toasts once the store's write is done.
pub const BLOCKED_TOAST: &str = msg!("Banner blocked in this community.");
pub const RESET_TOAST: &str = msg!("Banner and font reset.");

/// The toast of a refused block, with the reason.
#[must_use]
pub fn block_refused(reason: &str) -> String {
    tf!(
        msg!("Could not block the banner: {reason}"),
        reason = reason
    )
}

/// The toast of a refused reset, with the reason.
#[must_use]
pub fn reset_refused(reason: &str) -> String {
    tf!(
        msg!("Could not reset the banner and font: {reason}"),
        reason = reason
    )
}

/// A cosmetics row of the member menu that asks first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Asked {
    Block {
        guild: Snowflake,
        nameplate: Snowflake,
    },
    Reset {
        guild: Snowflake,
        user: Snowflake,
    },
}

impl Asked {
    /// The row `action` is one that asks first.
    #[must_use]
    pub fn of(action: &UserAction) -> Option<Self> {
        match action {
            UserAction::BlockNameplateHere { guild, nameplate } => Some(Self::Block {
                guild: *guild,
                nameplate: *nameplate,
            }),
            UserAction::ResetMemberCosmetics { guild, user } => Some(Self::Reset {
                guild: *guild,
                user: *user,
            }),
            _ => None,
        }
    }

    /// What the store is told once it is confirmed.
    #[must_use]
    pub fn action(self) -> UserAction {
        match self {
            Self::Block { guild, nameplate } => UserAction::BlockNameplateHere { guild, nameplate },
            Self::Reset { guild, user } => UserAction::ResetMemberCosmetics { guild, user },
        }
    }

    fn guild(self) -> Snowflake {
        match self {
            Self::Block { guild, .. } | Self::Reset { guild, .. } => guild,
        }
    }
}

/// A confirmed row whose result is not known yet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pending {
    asked: Asked,
    /// The refusal the store held when it was sent: one still shown is not this write's.
    before: Option<CosmeticsError>,
    /// A snapshot showed no refusal since it was sent (the store clears it when it takes the
    /// write): any refusal from then on is this write's.
    cleared: bool,
}

impl Pending {
    /// `asked`, sent now to `app`'s store.
    #[must_use]
    pub fn new(asked: Asked, app: &App) -> Self {
        let before = moderation_error(app, asked.guild()).cloned();
        Self {
            asked,
            cleared: before.is_none(),
            before,
        }
    }
}

/// The store's refusal of the last reset or blocklist change in `guild`.
#[must_use]
pub fn moderation_error(app: &App, guild: Snowflake) -> Option<&CosmeticsError> {
    app.cosmetics.moderation_error(guild)
}

/// The confirm of the row that asks, while it is open, naming the banner or the member from
/// `app`'s store.
#[must_use]
pub fn confirm_model(state: &super::State, app: &App) -> Option<ConfirmModel> {
    let (title, body, primary) = match state.cosmetics_confirm? {
        Asked::Block { guild, nameplate } if personal_banner_in(app, guild, nameplate) => (
            BLOCK_PERSONAL_NAMEPLATE_HERE,
            t(BLOCK_PERSONAL_CONFIRM_BODY).to_owned(),
            BLOCK_CONFIRM_BUTTON,
        ),
        Asked::Block { nameplate, .. } => (
            BLOCK_NAMEPLATE_HERE,
            block_confirm_body(
                crate::screens::entity_settings::guild::moderation::banner_name(app, nameplate)
                    .as_deref(),
            ),
            BLOCK_CONFIRM_BUTTON,
        ),
        Asked::Reset { guild, user } => (
            RESET_MEMBER_COSMETICS,
            reset_confirm_body(Some(&flaxative_core::selectors::members::display_name(
                app,
                user,
                Some(guild),
            ))),
            RESET_CONFIRM_BUTTON,
        ),
    };
    Some(ConfirmModel {
        kind: Kind::Cosmetics,
        message: None,
        title: t(title).to_owned(),
        body,
        primary: t(primary).to_owned(),
        danger: true,
        shift_tip: false,
        preview: false,
        alert: false,
        waiting: false,
    })
}

/// Whether `nameplate` is a member's own banner, as a member of `guild` shows it (personal
/// name banners: the server marks it `personal`). Only on a server with them (the last live
/// READY listed them, with member cosmetics): anywhere else the mark is not read.
fn personal_banner_in(app: &App, guild: Snowflake, nameplate: Snowflake) -> bool {
    if !(app.session.personal_nameplates && app.cosmetics_supported()) {
        return false;
    }
    app.guilds.by_id.get(&guild).is_some_and(|record| {
        record.members.values().any(|member| {
            member
                .cosmetics
                .as_ref()
                .and_then(|cosmetics| cosmetics.nameplate.as_ref())
                .is_some_and(|plate| plate.personal && plate.id == nameplate)
        })
    })
}

/// Whether the store shows `asked` as done.
fn done(app: &App, asked: Asked) -> Option<bool> {
    match asked {
        Asked::Block { guild, nameplate } => Some(
            app.cosmetics
                .blocklists
                .get(&guild)
                .is_some_and(|list| list.contains(&nameplate)),
        ),
        Asked::Reset { guild, user } => {
            let member = app.guilds.by_id.get(&guild)?.members.get(&user)?;
            Some(
                member
                    .cosmetics
                    .as_ref()
                    .is_none_or(fluxer_proto::models::MemberCosmetics::is_empty),
            )
        }
    }
}

/// The toast of `pending`'s result once a snapshot of `app` shows it, and `pending` is then
/// forgotten; also forgotten, saying nothing, once the community, the member or the
/// capability is gone.
pub fn follow(pending: &mut Option<Pending>, app: &App) -> Option<String> {
    let current = pending.as_mut()?;
    let asked = current.asked;
    if !app.cosmetics_supported() || !app.guilds.by_id.contains_key(&asked.guild()) {
        *pending = None;
        return None;
    }
    match moderation_error(app, asked.guild()) {
        None => current.cleared = true,
        Some(error) if current.cleared || current.before.as_ref() != Some(error) => {
            let reason = crate::screens::entity_settings::guild::moderation::error_text(
                error,
                app.notif_settings.now(),
            );
            *pending = None;
            return Some(match asked {
                Asked::Block { .. } => block_refused(&reason),
                Asked::Reset { .. } => reset_refused(&reason),
            });
        }
        Some(_) => {}
    }
    match done(app, asked) {
        Some(true) => {
            *pending = None;
            Some(
                t(match asked {
                    Asked::Block { .. } => BLOCKED_TOAST,
                    Asked::Reset { .. } => RESET_TOAST,
                })
                .to_owned(),
            )
        }
        Some(false) => None,
        None => {
            *pending = None;
            None
        }
    }
}
