//! Who may do what with member cosmetics in a community (Member cosmetics spec §5.4, §5.8,
//! §6.3; plan Task 21). Each answer is `false` while the account's server has no member
//! cosmetics ([`App::cosmetics_supported`]), so the UI hides the rows and the store sends
//! nothing.
//!
//! - Upload a banner: `CREATE_EXPRESSIONS` ([`can_upload`]).
//! - Rename or delete one of the community's banners: its creator with `CREATE_EXPRESSIONS`,
//!   anyone else with `MANAGE_EXPRESSIONS` ([`can_edit`]; the creator's `MANAGE_EXPRESSIONS`
//!   alone is not enough, as the fork's `checkModifyExpressionPermission`). An instance
//!   banner, or another community's, is never edited here.
//! - "Reset banner and font" on a member: `MANAGE_NICKNAMES` ([`can_reset`]).
//! - "Block this banner here" and "Banners from other communities": `MANAGE_GUILD`
//!   ([`can_block`]).
//! - The Banners tab of community settings: `CREATE_EXPRESSIONS` or `MANAGE_EXPRESSIONS`
//!   ([`can_open_banners_tab`]).
//!
//! The permissions are the user's in the community as a whole (the owner and
//! `ADMINISTRATOR` have all of them), as the server checks them.

use fluxer_proto::models::Nameplate;
use fluxer_proto::{Permissions, Snowflake};

use crate::app::App;
use crate::guilds::Guilds;

/// What the checks read from the store.
#[derive(Clone, Copy)]
pub(crate) struct Who<'a> {
    pub(crate) guilds: &'a Guilds,
    /// [`App::cosmetics_supported`].
    pub(crate) supported: bool,
    /// The logged-in user.
    pub(crate) me: Option<Snowflake>,
}

impl<'a> Who<'a> {
    pub(crate) fn of(app: &'a App) -> Self {
        Self {
            guilds: &app.guilds,
            supported: app.cosmetics_supported(),
            me: app.session.user().map(|user| user.id),
        }
    }

    /// The user's permissions in `guild`; nothing without the capability, logged out or in
    /// a community the account is not in.
    fn permissions(self, guild: Snowflake) -> Permissions {
        match self.me {
            Some(me) if self.supported && self.guilds.by_id.contains_key(&guild) => {
                self.guilds.guild_permissions(me, guild)
            }
            _ => Permissions::empty(),
        }
    }

    pub(crate) fn can_upload(self, guild: Snowflake) -> bool {
        self.permissions(guild)
            .contains(Permissions::CREATE_EXPRESSIONS)
    }

    pub(crate) fn can_edit(self, guild: Snowflake, nameplate: &Nameplate) -> bool {
        if nameplate.guild_id != Some(guild) {
            return false;
        }
        // As the fork's `checkModifyExpressionPermission`: exactly CREATE_EXPRESSIONS for the
        // creator, MANAGE_EXPRESSIONS for anyone else.
        let created = match (self.me, nameplate.user.as_ref()) {
            (Some(me), Some(user)) => user.id == me,
            _ => false,
        };
        let needed = if created {
            Permissions::CREATE_EXPRESSIONS
        } else {
            Permissions::MANAGE_EXPRESSIONS
        };
        self.permissions(guild).contains(needed)
    }

    pub(crate) fn can_manage_expressions(self, guild: Snowflake) -> bool {
        self.permissions(guild)
            .contains(Permissions::MANAGE_EXPRESSIONS)
    }

    pub(crate) fn can_reset(self, guild: Snowflake) -> bool {
        self.permissions(guild)
            .contains(Permissions::MANAGE_NICKNAMES)
    }

    pub(crate) fn can_block(self, guild: Snowflake) -> bool {
        self.permissions(guild).contains(Permissions::MANAGE_GUILD)
    }

    pub(crate) fn can_open_banners_tab(self, guild: Snowflake) -> bool {
        self.permissions(guild)
            .intersects(Permissions::CREATE_EXPRESSIONS | Permissions::MANAGE_EXPRESSIONS)
    }
}

/// Whether the user may upload a banner to `guild`: `CREATE_EXPRESSIONS`.
#[must_use]
pub fn can_upload(app: &App, guild: Snowflake) -> bool {
    Who::of(app).can_upload(guild)
}

/// Whether the user may rename or delete `nameplate`, one of `guild`'s banners: its creator
/// with `CREATE_EXPRESSIONS`, anyone else with `MANAGE_EXPRESSIONS`. `false` for an instance
/// banner or another community's.
#[must_use]
pub fn can_edit(app: &App, guild: Snowflake, nameplate: &Nameplate) -> bool {
    Who::of(app).can_edit(guild, nameplate)
}

/// Whether the user may take a member's banner and font off in `guild`:
/// `MANAGE_NICKNAMES`.
#[must_use]
pub fn can_reset(app: &App, guild: Snowflake) -> bool {
    Who::of(app).can_reset(guild)
}

/// Whether the user may block banners from other communities in `guild`: `MANAGE_GUILD`.
#[must_use]
pub fn can_block(app: &App, guild: Snowflake) -> bool {
    Who::of(app).can_block(guild)
}

/// Whether community settings show the Banners tab for `guild`: `CREATE_EXPRESSIONS` or
/// `MANAGE_EXPRESSIONS`, and the capability.
#[must_use]
pub fn can_open_banners_tab(app: &App, guild: Snowflake) -> bool {
    Who::of(app).can_open_banners_tab(guild)
}
