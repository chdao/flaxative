//! The guild menu of the guild rail and the guild header (Daily use spec §3.2 (d)), and the
//! menu of the channel list's empty area.
//!
//! As the original's desktop menu (`AM/GuildContextMenu.tsx`,
//! `AM/items/GuildMenuData.tsx:314-497`), with the rows of features not built here left
//! out ("Privacy settings", "Delete my messages", developer items: spec §3.2 "O"). "Create
//! channel" and "Create category" are #663's; "Community settings ▸" is Server
//! administration 20's (spec §3.1 row 36). "Edit community profile" shows on every server
//! (Community profiles 7, #1092; spec §5.9): it opens Settings → Profile with the community
//! as the scope (`GuildMenuItems.tsx:83-99`), except on a server with member cosmetics,
//! where it keeps opening the sheet of the community's name banner and name font (member
//! cosmetics Task 30), which leads to that page. The channel list's menu is
//! `AM/ChannelListContextMenu.tsx`.

use flaxative_i18n::{msg, t};
use fluxer_proto::Snowflake;

use super::{MenuItem, MenuItemId, MenuItemKind, MenuModel, mute};
use crate::admin::{AdminAction, GuildTab, perms};
use crate::app::App;
use crate::event::{ChannelCreateAction, IdKind, InviteAction, MuteTarget, UserAction};
use crate::{channel_create, invites, notif_settings, read_state};

/// The menu of a guild the user is in; empty for any other.
#[must_use]
pub fn guild(app: &App, guild_id: Snowflake) -> MenuModel {
    if !app.guilds.by_id.contains_key(&guild_id) {
        return MenuModel::default();
    }

    let mut quick = Vec::new();
    if read_state::guild_has_unread(app, guild_id) {
        quick.push(MenuItem::action(
            "mark-read",
            t(msg!("Mark as read")),
            UserAction::MarkGuildRead(guild_id),
        ));
    }
    // `InviteUtils.getInvitableChannelId`.
    if let Some(channel_id) = invites::invite_channel(app, guild_id) {
        quick.push(MenuItem::action(
            "invite-members",
            t(msg!("Invite members")),
            UserAction::Invite(InviteAction::Create { channel_id }),
        ));
    }
    quick.extend(community_settings(app, guild_id));
    quick.extend(create_rows(app, guild_id));

    // `GuildMenuData.tsx:436-442`: "Edit community profile" after "Notification settings"
    // (and the left-out "Privacy settings"), on every server (Community profiles spec §5.9,
    // Q2). With member cosmetics it opens their sheet, whose row leads to the profile page.
    let settings = vec![
        MenuItem::action(
            "notification-settings",
            t(msg!("Notification settings")),
            UserAction::OpenNotificationSettings { guild_id },
        ),
        MenuItem::action(
            "edit-community-profile",
            t(EDIT_COMMUNITY_PROFILE),
            if app.cosmetics_supported() {
                UserAction::OpenCosmeticsPicker(guild_id)
            } else {
                UserAction::OpenCommunityProfile(guild_id)
            },
        ),
    ];

    let hide = vec![hide_muted_row(app, guild_id)];

    let mut danger = Vec::new();
    if invites::can_leave_guild(app, guild_id) {
        danger.push(
            MenuItem::action(
                "leave-community",
                t(msg!("Leave community")),
                UserAction::LeaveGuild {
                    guild_id,
                    confirmed: false,
                },
            )
            .with_danger(),
        );
    }

    let ids = vec![MenuItem::action(
        "copy-community-id",
        t(msg!("Copy community ID")),
        UserAction::CopyId(IdKind::Guild, guild_id),
    )];

    let mute = vec![mute::item(
        app,
        MuteTarget::Guild(guild_id),
        mute::MUTE_COMMUNITY,
    )];

    // `debugItems`: "Debug community" in its own group in developer mode (#1243).
    let debug: Vec<MenuItem> = crate::record_debug::row_if_shown(
        app,
        crate::record_debug::RecordDebug {
            kind: crate::record_debug::RecordKind::Community,
            id: guild_id,
        },
    )
    .into_iter()
    .collect();

    MenuModel {
        groups: vec![quick, settings, hide, danger, debug, ids, mute],
    }
}

/// The menu of the channel list's empty area (`AM/ChannelListContextMenu.tsx`): "Hide muted
/// channels"; "Create channel" and "Create category" with `MANAGE_CHANNELS`; "Invite
/// people" where the user may invite. Empty for a guild the user is not in.
#[must_use]
pub fn channel_list(app: &App, guild_id: Snowflake) -> MenuModel {
    if !app.guilds.by_id.contains_key(&guild_id) {
        return MenuModel::default();
    }
    let invite = invites::invite_channel(app, guild_id)
        .map(|channel_id| {
            MenuItem::action(
                "invite-people",
                t(msg!("Invite people")),
                UserAction::Invite(InviteAction::Create { channel_id }),
            )
        })
        .into_iter()
        .collect();
    MenuModel {
        groups: vec![
            vec![hide_muted_row(app, guild_id)],
            create_rows(app, guild_id),
            invite,
        ],
    }
}

/// `EDIT_COMMUNITY_PROFILE_DESCRIPTOR` (`GuildMenuData.tsx:98`): the row that opens the
/// community's profile in Settings → Profile, or, with member cosmetics, the sheet of its name
/// banner and name font (member cosmetics plan Task 30; Community profiles spec §5.9).
pub const EDIT_COMMUNITY_PROFILE: &str = msg!("Edit community profile");

/// `GUILD_SETTINGS_LABEL_DESCRIPTOR` (`GuildSettingsConstants.ts:237`).
pub const COMMUNITY_SETTINGS: &str = msg!("Community settings");

/// "Community settings ▸" (`GuildMenuData.tsx:355-385`): one row per tab
/// [`perms::settings_tabs`] lets the user open, by its label, each opening the settings on
/// that tab (the Members row opens the members page); the row itself opens them on the
/// first tab (`onTriggerSelect`). `None` when no tab is allowed: the tabs sub-project 10
/// builds (Activity log, Emoji, Webhooks, …) do not count (spec §6.2 "Tabs").
fn community_settings(app: &App, guild_id: Snowflake) -> Option<MenuItem> {
    let tabs = perms::settings_tabs(app, guild_id);
    if tabs.is_empty() {
        return None;
    }
    let items = tabs
        .into_iter()
        .map(|tab| {
            MenuItem::action(
                tab_row_id(tab),
                tab.label(),
                UserAction::Admin(AdminAction::OpenGuildSettings {
                    guild_id,
                    tab: Some(tab),
                }),
            )
        })
        .collect();
    Some(MenuItem {
        id: MenuItemId::COMMUNITY_SETTINGS,
        label: t(COMMUNITY_SETTINGS).to_owned(),
        kind: MenuItemKind::Submenu {
            items,
            on_press: Some(UserAction::Admin(AdminAction::OpenGuildSettings {
                guild_id,
                tab: None,
            })),
        },
        danger: false,
        hint: None,
    })
}

/// The id of a tab's row in "Community settings ▸".
fn tab_row_id(tab: GuildTab) -> MenuItemId {
    match tab {
        GuildTab::Overview => MenuItemId::COMMUNITY_SETTINGS_OVERVIEW,
        GuildTab::Roles => MenuItemId::COMMUNITY_SETTINGS_ROLES,
        GuildTab::Moderation => MenuItemId::COMMUNITY_SETTINGS_MODERATION,
        GuildTab::Members => MenuItemId::COMMUNITY_SETTINGS_MEMBERS,
        GuildTab::Invites => MenuItemId::COMMUNITY_SETTINGS_INVITES,
        GuildTab::Bans => MenuItemId::COMMUNITY_SETTINGS_BANS,
        GuildTab::Banners => MenuItemId::COMMUNITY_SETTINGS_BANNERS,
        GuildTab::Soundboard => MenuItemId::COMMUNITY_SETTINGS_SOUNDBOARD,
        GuildTab::Tag => MenuItemId::COMMUNITY_SETTINGS_TAG,
    }
}

/// "Create channel" and "Create category" (#663), with `MANAGE_CHANNELS` in the guild.
fn create_rows(app: &App, guild_id: Snowflake) -> Vec<MenuItem> {
    if !channel_create::can_create(app, guild_id) {
        return Vec::new();
    }
    vec![
        MenuItem::action(
            "create-channel",
            t(channel_create::CREATE_CHANNEL),
            UserAction::ChannelCreate(ChannelCreateAction::Open {
                guild_id,
                parent_id: None,
            }),
        ),
        MenuItem::action(
            "create-category",
            t(channel_create::CREATE_CATEGORY),
            UserAction::ChannelCreate(ChannelCreateAction::OpenCategory { guild_id }),
        ),
    ]
}

/// The "Hide muted channels" checkbox: the guild's `hide_muted_channels`.
fn hide_muted_row(app: &App, guild_id: Snowflake) -> MenuItem {
    let hidden = notif_settings::hides_muted_channels(app, guild_id);
    MenuItem {
        id: "hide-muted-channels".into(),
        label: t(msg!("Hide muted channels")).to_owned(),
        kind: MenuItemKind::Toggle {
            checked: hidden,
            action: UserAction::SetHideMutedChannels {
                guild_id,
                hide: !hidden,
            },
        },
        danger: false,
        hint: None,
    }
}
