//! The community and channel Invites tabs (spec §3.5, §3.6): list, copy, revoke, pause
//! invites.
//!
//! As `GT/GuildInvitesTab.tsx` and `CT/ChannelInvitesTab.tsx`: the list is fetched when the
//! tab opens (`GET /guilds/{id}/invites`, `GET /channels/{id}/invites`); each row
//! (`feat/invite/components/InviteListItem.tsx`) shows the inviter, the channel (community
//! tab only), the code with "Copy invite link", the uses and either the expiry countdown
//! (`useInviteCountdown`) or the age (`InviteDateToggle`), and "Revoke invite"
//! (`DELETE /invites/{code}`, asked first). `INVITE_CREATE` and `INVITE_DELETE` update the
//! open list and an invite that runs out leaves it (`Invites.filterAlive`); while a list
//! with expiring invites is open the store ticks every second so the countdown follows the
//! store's clock. "Pause invites" is Server administration 11's ([`super::guild`]);
//! "Create invite" (channel tab) is Daily use's invite modal
//! ([`InviteAction::Create`](crate::InviteAction::Create)).

use std::collections::BTreeMap;
use std::time::Duration;

use flaxative_i18n::{msg, t, tc, tf};
use fluxer_proto::models::{InviteMetadata, UserPartial, guild_features};
use fluxer_proto::{ChannelType, GatewayEvent, Permissions, Snowflake, Timestamp};

use super::channel::ChannelTab;
use super::guild::GuildTab;
use super::{Admin, AdminAction, AdminCtx, Loadable};
use crate::app::App;
use crate::chat::{ClipboardWrite, Confirm};
use crate::effect::{ApiRequest, Effect, Effects};
use crate::event::{ApiResult, CoreEvent, UserAction};
use crate::ids::{EffectId, TimerId};
use crate::invites::{can_invite, invite_url};

/// Both tabs' heading.
pub const INVITES: &str = msg!("Invites");
/// The community tab's line under the heading (`GuildInvitesTab.tsx`).
pub const GUILD_INVITES_SUBTITLE: &str = msg!(
    "View all invites for this community. To create a new invite, go to a channel and use the invite button."
);
/// The channel tab's line under the heading (`ChannelInvitesTab.tsx`).
pub const CHANNEL_INVITES_SUBTITLE: &str = msg!("Manage invite links for this channel.");
/// The channel tab's button and its empty slate's action.
pub const CREATE_INVITE: &str = msg!("Create invite");
/// The date toggle (`InviteDateToggle.tsx`).
pub const SHOW_CREATED_DATE: &str = msg!("Show creation date instead of expiration date");
/// The column headings (`InviteListHeader`).
pub const INVITER: &str = msg!("Inviter");
pub const CHANNEL: &str = msg!("Channel");
pub const CODE: &str = msg!("Code");
pub const USES: &str = msg!("Uses");
pub const CREATED: &str = msg!("Created");
pub const EXPIRES: &str = msg!("Expires");
/// The inviter the client does not know (`UNKNOWN_DESCRIPTOR`).
pub const UNKNOWN: &str = msg!("Unknown");
/// Under a channel that is in no category (`NO_CATEGORY_DESCRIPTOR`).
pub const NO_CATEGORY: &str = msg!("No category");
/// The date of an invite that never expires (`NEVER_DESCRIPTOR`).
pub const NEVER: &str = msg!("Never");
/// The countdown of an invite that has run out (`EXPIRED_DESCRIPTOR`).
pub const EXPIRED: &str = msg!("Expired");
/// The copy button's tooltip (`COPY_INVITE_LINK_DESCRIPTOR`).
pub const COPY_INVITE_LINK: &str = msg!("Copy invite link");
/// The revoke button's tooltip (`REVOKE_INVITE_DESCRIPTOR`).
pub const REVOKE_INVITE: &str = msg!("Revoke invite");
/// The toast after a copy (`TextCopyCommands.copy`).
pub const COPIED_TO_CLIPBOARD: &str = msg!("Copied to clipboard");
/// The revoke confirm's title and button (`ChannelInvitesTab.tsx`, `DELETE_INVITE_DESCRIPTOR`).
pub const DELETE_INVITE: &str = msg!("Delete invite");
/// The revoke confirm's text (`ARE_YOU_SURE_YOU_WANT_TO_DELETE_THIS_DESCRIPTOR`).
pub const DELETE_INVITE_TEXT: &str = msg!("Delete this invite? Can't be undone.");
/// The empty slates' title.
pub const NO_INVITE_LINKS: &str = msg!("No invite links");
/// The community tab's empty slate.
pub const GUILD_NO_INVITES_TEXT: &str = msg!(
    "This community doesn't have any invite links yet. Go to a channel and create an invite to invite people."
);
/// The channel tab's empty slate.
pub const CHANNEL_NO_INVITES_TEXT: &str = msg!(
    "This channel doesn't have any invite links yet. Create one to invite people to this channel."
);
/// The failure slates' title.
pub const FAILED_TO_LOAD_INVITES: &str = msg!("Failed to load invites");
/// The community tab's failure slate.
pub const GUILD_LOAD_FAILED_TEXT: &str = msg!("There was an error loading the invites. Try again.");
/// The channel tab's failure slate.
pub const CHANNEL_LOAD_FAILED_TEXT: &str =
    msg!("There was an error loading the invite links for this channel. Try again.");
/// The failure slates' button (`TRY_AGAIN_DESCRIPTOR`).
pub const TRY_AGAIN: &str = msg!("Try again");
/// The error modal's title when a revoke fails (`useInviteRevoke`).
pub const COULDNT_REVOKE_INVITE: &str = msg!("Couldn't revoke invite");
/// The error modal's text when a revoke fails.
pub const REVOKE_FAILED_TEXT: &str = msg!("The link may still work. Try again in a moment.");

/// How often the countdown is recomputed (`useInviteCountdown`'s interval).
pub const TICK: Duration = Duration::from_secs(1);

/// The Invites tabs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InviteListAction {
    /// "Revoke" an invite; without `confirmed` it asks first.
    Revoke { code: String, confirmed: bool },
    /// "Pause invites" / "Resume invites" (the `INVITES_DISABLED` feature); without
    /// `confirmed` it asks first.
    SetPaused {
        guild_id: Snowflake,
        paused: bool,
        confirmed: bool,
    },
    /// "Copy invite link" of a row.
    Copy { code: String },
    /// "Show creation date instead of expiration date".
    ShowCreatedDate(bool),
    /// "Try again" after the list failed to load.
    Retry,
}

/// Which Invites tab: the community's or the open channel's.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum InviteScope {
    Guild,
    Channel,
}

/// The last column of the list.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum DateColumn {
    /// The age of each invite.
    Created,
    /// The countdown to each invite's expiry (the default).
    #[default]
    Expires,
}

/// The expiry countdown of an invite (`useInviteCountdown`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Countdown {
    /// `DD:HH:MM:SS` (days only when there are some), or [`EXPIRED`].
    pub text: String,
    /// Drawn in the monospace font (every countdown but [`EXPIRED`]).
    pub monospace: bool,
}

/// The channel column of a community invite.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChannelCell {
    pub id: Snowflake,
    pub kind: ChannelType,
    pub name: String,
    /// The category's name, or [`NO_CATEGORY`]; `None` for a category itself.
    pub category: Option<String>,
}

/// One invite (`InviteListItem.tsx`).
#[derive(Clone, Debug, PartialEq)]
pub struct InviteRow {
    pub code: String,
    /// `{invite endpoint}/{code}`; `None` before the instance's endpoints are known.
    pub link: Option<String>,
    /// Who made it, for the avatar.
    pub inviter: Option<UserPartial>,
    /// Their name in the guild, or [`UNKNOWN`].
    pub inviter_name: String,
    /// The community tab's channel column; `None` in a channel's tab or for a channel the
    /// client does not know.
    pub channel: Option<ChannelCell>,
    pub uses: u32,
    /// 0: no limit.
    pub max_uses: u32,
    /// `uses / max_uses` with a limit, else `uses` (`formatNumber`).
    pub uses_text: String,
    pub created: Timestamp,
    /// `None`: the invite never expires.
    pub expires: Option<Countdown>,
    /// What the date column shows: the countdown or [`NEVER`], or the age
    /// (`formatShortRelativeTime`).
    pub date_text: String,
    pub date_monospace: bool,
}

/// What an Invites tab shows.
#[derive(Clone, Debug, PartialEq)]
pub struct InviteListModel {
    pub scope: InviteScope,
    pub guild_id: Snowflake,
    /// The channel of a channel's tab.
    pub channel_id: Option<Snowflake>,
    /// [`INVITES`].
    pub title: &'static str,
    /// [`GUILD_INVITES_SUBTITLE`] or [`CHANNEL_INVITES_SUBTITLE`].
    pub subtitle: &'static str,
    pub state: super::bans::ListState<Vec<InviteRow>>,
    /// The empty slate when the list has no invite.
    pub empty_text: Option<super::bans::Notice>,
    pub date_column: DateColumn,
    /// The guild has `INVITES_DISABLED`.
    pub paused: bool,
    /// The pause switch shows (MANAGE_GUILD).
    pub can_pause: bool,
    /// "Create invite" is enabled (channel tab only; `canInviteToChannel`).
    pub can_create: bool,
}

/// The Invites tabs' own state.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct InvitesTab {
    /// The date toggle; unchecked each time a tab opens.
    show_created: bool,
    /// The list requests out, by effect.
    fetching: BTreeMap<EffectId, Target>,
    /// The `DELETE /invites/{code}` out, by effect.
    revoking: BTreeMap<EffectId, String>,
    /// The countdown timer, while one is pending.
    tick: Option<TimerId>,
    /// The tabs that were open after the last event.
    open_guild: Option<Snowflake>,
    open_channel: Option<Snowflake>,
}

/// What a list request is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Target {
    Guild(Snowflake),
    Channel(Snowflake),
}

/// The open community Invites tab's guild.
fn open_guild(admin: &Admin) -> Option<Snowflake> {
    admin
        .guild_settings
        .as_ref()
        .filter(|settings| lists_invites(settings.tab))
        .map(|settings| settings.guild_id)
}

/// Whether the community settings' `tab` holds the community's invites: the Invites tab, and
/// the Tag tab, whose invite selector lists the ones that never expire (#1530).
fn lists_invites(tab: GuildTab) -> bool {
    matches!(tab, GuildTab::Invites | GuildTab::Tag)
}

/// The open channel Invites tab's channel.
fn open_channel(admin: &Admin) -> Option<Snowflake> {
    admin
        .channel_settings
        .as_ref()
        .filter(|settings| settings.tab == ChannelTab::Invites)
        .map(|settings| settings.channel_id)
}

/// The loaded lists of the open tabs.
fn open_lists(admin: &mut Admin) -> impl Iterator<Item = &mut Vec<InviteMetadata>> {
    let guild = admin
        .guild_settings
        .as_mut()
        .filter(|settings| lists_invites(settings.tab))
        .and_then(|settings| match &mut settings.invites {
            Loadable::Loaded(list) => Some(list),
            _ => None,
        });
    let channel = admin
        .channel_settings
        .as_mut()
        .filter(|settings| settings.tab == ChannelTab::Invites)
        .and_then(|settings| match &mut settings.invites {
            Loadable::Loaded(list) => Some(list),
            _ => None,
        });
    guild.into_iter().chain(channel)
}

/// The Invites tab of the open community (`InviteScope::Guild`) or channel
/// (`InviteScope::Channel`) settings, when it is the open tab.
#[must_use]
pub fn list_model(app: &App, scope: InviteScope) -> Option<InviteListModel> {
    let (guild_id, channel_id, invites) = match scope {
        InviteScope::Guild => {
            let settings = app
                .admin
                .guild_settings
                .as_ref()
                .filter(|settings| settings.tab == GuildTab::Invites)?;
            (settings.guild_id, None, &settings.invites)
        }
        InviteScope::Channel => {
            let settings = app
                .admin
                .channel_settings
                .as_ref()
                .filter(|settings| settings.tab == ChannelTab::Invites)?;
            let guild_id = app.channels.by_id.get(&settings.channel_id)?.guild_id?;
            (guild_id, Some(settings.channel_id), &settings.invites)
        }
    };
    let record = app.guilds.by_id.get(&guild_id)?;
    let me = app.session.user().map(|user| user.id);
    let can_pause = me.is_some_and(|me| {
        app.guilds
            .guild_permissions(me, guild_id)
            .contains(Permissions::MANAGE_GUILD)
    });
    let now = app.notif_settings.now();
    let date_column = if app.admin.invites_tab.show_created {
        DateColumn::Created
    } else {
        DateColumn::Expires
    };
    let guild_scope = scope == InviteScope::Guild;
    let (state, empty_text) = match invites {
        Loadable::Idle | Loadable::Loading => (super::bans::ListState::Loading, None),
        Loadable::Failed(_) => (
            super::bans::ListState::Failed(super::bans::Notice {
                title: Some(t(FAILED_TO_LOAD_INVITES)),
                description: t(if guild_scope {
                    GUILD_LOAD_FAILED_TEXT
                } else {
                    CHANNEL_LOAD_FAILED_TEXT
                }),
            }),
            None,
        ),
        Loadable::Loaded(list) => {
            let rows: Vec<InviteRow> = list
                .iter()
                .filter(|invite| !expired(invite, now))
                .map(|invite| row(app, guild_id, invite, guild_scope, date_column, now))
                .collect();
            let empty = rows.is_empty().then_some(super::bans::Notice {
                title: Some(t(NO_INVITE_LINKS)),
                description: t(if guild_scope {
                    GUILD_NO_INVITES_TEXT
                } else {
                    CHANNEL_NO_INVITES_TEXT
                }),
            });
            (super::bans::ListState::Rows(rows), empty)
        }
    };
    Some(InviteListModel {
        scope,
        guild_id,
        channel_id,
        title: t(INVITES),
        subtitle: t(if guild_scope {
            GUILD_INVITES_SUBTITLE
        } else {
            CHANNEL_INVITES_SUBTITLE
        }),
        state,
        empty_text,
        date_column,
        paused: record
            .guild
            .features
            .iter()
            .any(|feature| feature == guild_features::INVITES_DISABLED),
        can_pause,
        can_create: channel_id.is_some_and(|channel_id| can_invite(app, channel_id)),
    })
}

fn row(
    app: &App,
    guild_id: Snowflake,
    invite: &InviteMetadata,
    guild_scope: bool,
    date_column: DateColumn,
    now: Timestamp,
) -> InviteRow {
    let code = invite.invite.code.clone();
    let inviter = invite.invite.inviter.clone();
    let inviter_name = inviter.as_ref().map_or_else(
        || t(UNKNOWN).to_owned(),
        |user| {
            if app.users.get(user.id).is_some() {
                crate::selectors::members::display_name(app, user.id, Some(guild_id))
            } else {
                user.global_name
                    .clone()
                    .filter(|name| !name.is_empty())
                    .unwrap_or_else(|| user.username.clone())
            }
        },
    );
    let channel = if guild_scope {
        channel_cell(app, invite.invite.channel.id)
    } else {
        None
    };
    let expires = invite.invite.expires_at.map(|at| countdown(at, now));
    let (date_text, date_monospace) = match date_column {
        DateColumn::Created => (short_relative_time(invite.created_at, now), false),
        DateColumn::Expires => expires.as_ref().map_or_else(
            || (t(NEVER).to_owned(), false),
            |countdown| (countdown.text.clone(), countdown.monospace),
        ),
    };
    InviteRow {
        link: app
            .session
            .endpoints
            .as_ref()
            .map(|endpoints| invite_url(endpoints, &code)),
        code,
        inviter,
        inviter_name,
        channel,
        uses: invite.uses,
        max_uses: invite.max_uses,
        uses_text: if invite.max_uses > 0 {
            format!(
                "{} / {}",
                format_number(invite.uses),
                format_number(invite.max_uses)
            )
        } else {
            format_number(invite.uses)
        },
        created: invite.created_at,
        expires,
        date_text,
        date_monospace,
    }
}

/// The channel column (`InviteListItem.tsx`): the channel from the store, with its
/// category's name, or "No category"; nothing under a category itself.
fn channel_cell(app: &App, channel_id: Snowflake) -> Option<ChannelCell> {
    let channel = app.channels.by_id.get(&channel_id)?;
    let category = (channel.r#type != ChannelType::GuildCategory).then(|| {
        channel
            .parent_id
            .and_then(|parent| app.channels.by_id.get(&parent))
            .map_or_else(
                || t(NO_CATEGORY).to_owned(),
                |parent| parent.name.clone().unwrap_or_default(),
            )
    });
    Some(ChannelCell {
        id: channel.id,
        kind: channel.r#type,
        name: channel.name.clone().unwrap_or_default(),
        category,
    })
}

/// `useInviteCountdown`: the time left as `DD:HH:MM:SS` (`HH:MM:SS` under a day), or
/// [`EXPIRED`].
fn countdown(expires_at: Timestamp, now: Timestamp) -> Countdown {
    let remaining = expires_at.unix_millis() - now.unix_millis();
    if remaining <= 0 {
        return Countdown {
            text: t(EXPIRED).to_owned(),
            monospace: false,
        };
    }
    let seconds = remaining / 1000;
    let days = seconds / 86_400;
    let hours = (seconds % 86_400) / 3600;
    let minutes = (seconds % 3600) / 60;
    let secs = seconds % 60;
    let text = if days > 0 {
        format!("{days:02}:{hours:02}:{minutes:02}:{secs:02}")
    } else {
        format!("{hours:02}:{minutes:02}:{secs:02}")
    };
    Countdown {
        text,
        monospace: true,
    }
}

/// `formatShortRelativeTime` (`getShortRelativeTimeParts`): how long ago (or until) `at`,
/// in its largest whole unit: `now`, `5m`, `3h`, `2d`, `1w`, `4mo`, `2y` (a month is 30
/// days, a year 365).
#[must_use]
pub fn short_relative_time(at: Timestamp, now: Timestamp) -> String {
    let seconds = (now.unix_millis() - at.unix_millis()).abs() / 1000;
    let minutes = seconds / 60;
    let hours = minutes / 60;
    let days = hours / 24;
    const CTX: &str = "short-relative-time";
    if seconds < 60 {
        tc(CTX, msg!(ctx: "short-relative-time", "now")).to_owned()
    } else if minutes < 60 {
        tf!(ctx: CTX, msg!(ctx: "short-relative-time", "{count, plural, one {#m} other {#m}}"), count = minutes)
    } else if hours < 24 {
        tf!(ctx: CTX, msg!(ctx: "short-relative-time", "{count, plural, one {#h} other {#h}}"), count = hours)
    } else if days < 7 {
        tf!(ctx: CTX, msg!(ctx: "short-relative-time", "{count, plural, one {#d} other {#d}}"), count = days)
    } else if days < 30 {
        tf!(ctx: CTX, msg!(ctx: "short-relative-time", "{count, plural, one {#w} other {#w}}"), count = days / 7)
    } else if days < 365 {
        tf!(ctx: CTX, msg!(ctx: "short-relative-time", "{count, plural, one {#mo} other {#mo}}"), count = days / 30)
    } else {
        tf!(ctx: CTX, msg!(ctx: "short-relative-time", "{count, plural, one {#y} other {#y}}"), count = days / 365)
    }
}

/// `formatNumber` in English: digits grouped by thousands with commas.
fn format_number(value: u32) -> String {
    let digits = value.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, ch) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// `Invites.expired`: the invite's expiry has passed.
fn expired(invite: &InviteMetadata, now: Timestamp) -> bool {
    invite
        .invite
        .expires_at
        .is_some_and(|at| at.unix_millis() <= now.unix_millis())
}

/// `withInvite`: replace the invite with the same code, or add it at the end.
fn with_invite(list: &mut Vec<InviteMetadata>, invite: &InviteMetadata) {
    match list
        .iter_mut()
        .find(|existing| existing.invite.code == invite.invite.code)
    {
        Some(existing) => existing.clone_from(invite),
        None => list.push(invite.clone()),
    }
}

/// Whether `code` is listed in an open tab.
fn listed(admin: &mut Admin, code: &str) -> bool {
    open_lists(admin).any(|list| list.iter().any(|invite| invite.invite.code == code))
}

/// Every Invites tab event.
pub(crate) fn reduce(
    admin: &mut Admin,
    event: &CoreEvent,
    ctx: &AdminCtx<'_>,
    confirm: &mut Option<Confirm>,
    effects: &mut Effects<'_>,
) {
    match event {
        CoreEvent::User(UserAction::Admin(AdminAction::Invites(action))) => {
            on_action(admin, action, ctx, confirm, effects);
        }
        CoreEvent::Api(ApiResult::GuildInvites { guild_id, invites }) => {
            admin
                .invites_tab
                .fetching
                .retain(|_, target| *target != Target::Guild(*guild_id));
            if open_guild(admin) == Some(*guild_id)
                && let Some(settings) = admin.guild_settings.as_mut()
            {
                settings.invites = Loadable::Loaded(alive(invites, ctx.now));
            }
        }
        CoreEvent::Api(ApiResult::ChannelInvites {
            channel_id,
            invites,
        }) => {
            admin
                .invites_tab
                .fetching
                .retain(|_, target| *target != Target::Channel(*channel_id));
            if open_channel(admin) == Some(*channel_id)
                && let Some(settings) = admin.channel_settings.as_mut()
            {
                settings.invites = Loadable::Loaded(alive(invites, ctx.now));
            }
        }
        CoreEvent::Api(ApiResult::InviteCreated { invite, .. }) => {
            created(admin, invite, ctx.now);
        }
        CoreEvent::Gateway(GatewayEvent::InviteCreate(invite)) => created(admin, invite, ctx.now),
        CoreEvent::Api(ApiResult::InviteDeleted { code }) => {
            admin
                .invites_tab
                .revoking
                .retain(|_, revoking| revoking != code);
            deleted(admin, code);
        }
        CoreEvent::Gateway(GatewayEvent::InviteDelete { code, .. }) => deleted(admin, code),
        CoreEvent::EffectFailed { id, .. } => {
            if let Some(target) = admin.invites_tab.fetching.remove(id) {
                let loadable = match target {
                    Target::Guild(guild_id) => admin
                        .guild_settings
                        .as_mut()
                        .filter(|settings| settings.guild_id == guild_id)
                        .map(|settings| &mut settings.invites),
                    Target::Channel(channel_id) => admin
                        .channel_settings
                        .as_mut()
                        .filter(|settings| settings.channel_id == channel_id)
                        .map(|settings| &mut settings.invites),
                };
                if let Some(loadable) = loadable
                    && matches!(loadable, Loadable::Loading)
                {
                    *loadable = Loadable::Failed(t(FAILED_TO_LOAD_INVITES).to_owned());
                }
            } else if admin.invites_tab.revoking.remove(id).is_some() {
                admin.error = Some(format!(
                    "{}. {}",
                    t(COULDNT_REVOKE_INVITE),
                    t(REVOKE_FAILED_TEXT)
                ));
            }
        }
        CoreEvent::Timer(id) if admin.invites_tab.tick == Some(*id) => {
            admin.invites_tab.tick = None;
            for list in open_lists(admin) {
                list.retain(|invite| !expired(invite, ctx.now));
            }
        }
        _ => {}
    }
}

fn on_action(
    admin: &mut Admin,
    action: &InviteListAction,
    ctx: &AdminCtx<'_>,
    confirm: &mut Option<Confirm>,
    effects: &mut Effects<'_>,
) {
    match action {
        InviteListAction::Revoke { code, confirmed } => {
            if !listed(admin, code) {
                return;
            }
            let asked = Confirm::RevokeInvite { code: code.clone() };
            if !confirmed {
                *confirm = Some(asked);
                return;
            }
            if confirm.as_ref() == Some(&asked) {
                *confirm = None;
            }
            let id = effects.api(ApiRequest::DeleteInvite { code: code.clone() });
            admin.invites_tab.revoking.insert(id, code.clone());
        }
        InviteListAction::Copy { code } => {
            if !listed(admin, code) {
                return;
            }
            if let Some(endpoints) = ctx.session.endpoints.as_ref() {
                effects.push(Effect::Clipboard(ClipboardWrite::Text(invite_url(
                    endpoints, code,
                ))));
                admin.toast = Some(t(COPIED_TO_CLIPBOARD).to_owned());
            }
        }
        InviteListAction::ShowCreatedDate(on) => {
            if open_guild(admin).is_some() || open_channel(admin).is_some() {
                admin.invites_tab.show_created = *on;
            }
        }
        InviteListAction::Retry => {
            if let Some(settings) = admin
                .guild_settings
                .as_mut()
                .filter(|settings| settings.tab == GuildTab::Invites)
                && matches!(settings.invites, Loadable::Failed(_))
            {
                settings.invites = Loadable::Loading;
                let guild_id = settings.guild_id;
                fetch(admin, Target::Guild(guild_id), effects);
            }
            if let Some(settings) = admin
                .channel_settings
                .as_mut()
                .filter(|settings| settings.tab == ChannelTab::Invites)
                && matches!(settings.invites, Loadable::Failed(_))
            {
                settings.invites = Loadable::Loading;
                let channel_id = settings.channel_id;
                fetch(admin, Target::Channel(channel_id), effects);
            }
        }
        // Server administration 11 ([`super::guild`]).
        InviteListAction::SetPaused { .. } => {}
    }
}

/// `INVITE_CREATE`, or an invite made by the invite modal: into the open list of its guild
/// and of its channel (`Invites.handleInviteCreate`), unless it has run out.
fn created(admin: &mut Admin, invite: &InviteMetadata, now: Timestamp) {
    if expired(invite, now) {
        return;
    }
    let guild_id = invite.invite.guild.as_ref().map(|guild| guild.id);
    if let Some(settings) = admin
        .guild_settings
        .as_mut()
        .filter(|settings| lists_invites(settings.tab) && Some(settings.guild_id) == guild_id)
        && let Loadable::Loaded(list) = &mut settings.invites
    {
        with_invite(list, invite);
    }
    if let Some(settings) = admin.channel_settings.as_mut().filter(|settings| {
        settings.tab == ChannelTab::Invites && settings.channel_id == invite.invite.channel.id
    }) && let Loadable::Loaded(list) = &mut settings.invites
    {
        with_invite(list, invite);
    }
}

/// `INVITE_DELETE` or the answer to a revoke: out of every open list.
fn deleted(admin: &mut Admin, code: &str) {
    for list in open_lists(admin) {
        list.retain(|invite| invite.invite.code != code);
    }
}

/// The invites of an answer that have not run out (`Invites.filterAliveAll`).
fn alive(invites: &[InviteMetadata], now: Timestamp) -> Vec<InviteMetadata> {
    invites
        .iter()
        .filter(|invite| !expired(invite, now))
        .cloned()
        .collect()
}

fn fetch(admin: &mut Admin, target: Target, effects: &mut Effects<'_>) {
    let id = effects.api(match target {
        Target::Guild(guild_id) => ApiRequest::FetchGuildInvites { guild_id },
        Target::Channel(channel_id) => ApiRequest::FetchChannelInvites { channel_id },
    });
    admin.invites_tab.fetching.insert(id, target);
}

/// After every event: a tab that just opened fetches its list; a tab that closed forgets
/// it and the date toggle; while an open list has an invite that expires, a tick is
/// pending.
pub(crate) fn sync(admin: &mut Admin, effects: &mut Effects<'_>) {
    let guild = open_guild(admin);
    if guild != admin.invites_tab.open_guild {
        admin.invites_tab.open_guild = guild;
        admin.invites_tab.show_created = false;
        if let Some(guild_id) = guild {
            if let Some(settings) = admin.guild_settings.as_mut() {
                settings.invites = Loadable::Loading;
            }
            fetch(admin, Target::Guild(guild_id), effects);
        }
    }
    let channel = open_channel(admin);
    if channel != admin.invites_tab.open_channel {
        admin.invites_tab.open_channel = channel;
        admin.invites_tab.show_created = false;
        if let Some(channel_id) = channel {
            if let Some(settings) = admin.channel_settings.as_mut() {
                settings.invites = Loadable::Loading;
            }
            fetch(admin, Target::Channel(channel_id), effects);
        }
    }
    if let Some(settings) = admin
        .guild_settings
        .as_mut()
        .filter(|settings| !lists_invites(settings.tab))
    {
        settings.invites = Loadable::Idle;
    }
    if let Some(settings) = admin
        .channel_settings
        .as_mut()
        .filter(|settings| settings.tab != ChannelTab::Invites)
    {
        settings.invites = Loadable::Idle;
    }
    let counting =
        open_lists(admin).any(|list| list.iter().any(|invite| invite.invite.expires_at.is_some()));
    if counting && admin.invites_tab.tick.is_none() {
        admin.invites_tab.tick = Some(effects.schedule(TICK));
    }
}
