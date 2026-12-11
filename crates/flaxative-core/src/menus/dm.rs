//! The DM and group DM menu of the DM list (Daily use spec §3.2 (f)).
//!
//! As the original's desktop menus (`AM/DMContextMenu.tsx`, `AM/GroupDMContextMenu.tsx:108-131`,
//! data `AM/items/DMMenuData.tsx:468-702`): the menu data without its mute rows, then a last
//! group with the mute row ("Mute @{name}" / "Mute {groupName}", Daily use 12's
//! [`mute::item`]). Favourites, "Edit group", "Invites" and "Delete my messages" are not
//! built (spec §3.2 "O"); the developer items are "Debug user" and "Debug channel"
//! ([`crate::record_debug`], #1243).

use flaxative_i18n::{msg, t};
use fluxer_proto::models::RelationshipType;
use fluxer_proto::{ChannelType, Snowflake};

use super::user::{
    add_note, block_row, change_friend_nickname_row, close_dm, copy_user_id, friend_row,
    friendly_bot, invite_to_community, view_profile,
};
use super::{MenuItem, MenuModel, mute};
use crate::app::App;
use crate::chat::dms;
use crate::event::{FriendAction, IdKind, MuteTarget, UserAction};
use crate::selectors::dm_name;
use crate::{read_state, social};

/// The menu of a DM or group DM; empty for any other channel.
#[must_use]
pub fn dm(app: &App, channel_id: Snowflake) -> MenuModel {
    let Some(channel) = app.channels.by_id.get(&channel_id) else {
        return MenuModel::default();
    };
    let group = match channel.r#type {
        ChannelType::Dm => false,
        ChannelType::GroupDm => true,
        _ => return MenuModel::default(),
    };
    let me = app.session.user().map(|user| user.id);
    // The other user of a DM (`useDMMenuData(channel, recipient)`); none for a group.
    let recipient = (!group)
        .then(|| {
            channel
                .recipients
                .iter()
                .find(|user| Some(user.id) != me)
                .or_else(|| channel.recipients.first())
        })
        .flatten()
        .map(|user| app.users.get(user.id).unwrap_or(user));
    let restricted = recipient.is_some_and(|user| user.system);
    let bot = recipient.is_some_and(|user| user.bot);
    let relationship = recipient
        .and_then(|user| social::relationship(app, user.id))
        .map(|relationship| relationship.r#type);

    let mut groups: Vec<Vec<MenuItem>> = Vec::new();

    if read_state::has_unread_messages(app, channel_id) {
        groups.push(vec![MenuItem::action(
            "mark-read",
            t(msg!("Mark as read")),
            UserAction::MarkRead(channel_id),
        )]);
    }

    if let Some(user) = recipient {
        let mut rows = vec![view_profile(user.id, None)];
        if !restricted && !bot && !app.voice.calls.by_channel.contains_key(&channel_id) {
            rows.push(MenuItem::action(
                "voice-call",
                t(msg!("Voice call")),
                UserAction::StartCall(channel_id),
            ));
        }
        if !restricted {
            rows.push(add_note(user.id));
        }
        if !restricted && relationship == Some(RelationshipType::Friend) {
            rows.push(change_friend_nickname_row(app, user.id));
        }
        groups.push(rows);
    }

    let pinned = dms::is_pinned(app, channel_id);
    let (id, label) = match (group, pinned) {
        (false, false) => ("pin-dm", t(msg!("Pin DM"))),
        (false, true) => ("unpin-dm", t(msg!("Unpin DM"))),
        (true, false) => ("pin-group-dm", t(msg!("Pin group DM"))),
        (true, true) => ("unpin-group-dm", t(msg!("Unpin group DM"))),
    };
    groups.push(vec![MenuItem::action(
        id,
        label,
        UserAction::PinDm {
            channel_id,
            pin: !pinned,
        },
    )]);

    if let Some(user) = recipient
        && !restricted
        && (!bot || friendly_bot(user))
    {
        let mut rows = Vec::new();
        if !bot {
            rows.extend(invite_to_community(app, user.id));
        }
        match relationship {
            Some(RelationshipType::Friend) => rows.push(
                friend_row(
                    "remove-friend",
                    t(msg!("Remove friend")),
                    FriendAction::Remove(user.id),
                )
                .with_danger(),
            ),
            Some(RelationshipType::IncomingRequest) => rows.push(friend_row(
                "accept-friend-request",
                t(msg!("Accept friend request")),
                FriendAction::Accept(user.id),
            )),
            Some(RelationshipType::OutgoingRequest | RelationshipType::Blocked) => {}
            Some(RelationshipType::Unknown(_)) | None => rows.push(friend_row(
                "add-friend",
                t(msg!("Add friend")),
                FriendAction::Send(user.id),
            )),
        }
        rows.push(block_row(
            user.id,
            relationship == Some(RelationshipType::Blocked),
        ));
        groups.push(rows);
    }

    groups.push(vec![if group {
        MenuItem::action(
            "leave-group",
            t(msg!("Leave group")),
            UserAction::LeaveGroup {
                channel_id,
                silent: false,
                confirmed: false,
            },
        )
        .with_danger()
    } else {
        close_dm(channel_id)
    }]);

    // `advancedItems` (developer mode, #1243): "Debug user" for a DM's other user, then
    // "Debug channel".
    let mut advanced = Vec::new();
    if let Some(user) = recipient {
        advanced.extend(crate::record_debug::row_if_shown(
            app,
            crate::record_debug::RecordDebug {
                kind: crate::record_debug::RecordKind::User,
                id: user.id,
            },
        ));
    }
    advanced.extend(super::channel::debug_channel(app, channel_id));
    groups.push(advanced);

    let mut copies = Vec::new();
    if let Some(user) = recipient {
        copies.push(copy_user_id(user.id));
    }
    copies.push(MenuItem::action(
        "copy-channel-id",
        t(msg!("Copy channel ID")),
        UserAction::CopyId(IdKind::Channel, channel_id),
    ));
    groups.push(copies);

    // `MuteDMMenuItem`: "@{name}" for a DM, the group's name for a group.
    let name = dm_name(app, channel);
    let label = if group { name } else { format!("@{name}") };
    groups.push(vec![mute::item_named(
        app,
        MuteTarget::Dm(channel_id),
        &label,
    )]);

    MenuModel { groups }
}
