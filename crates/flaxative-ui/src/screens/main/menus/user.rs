//! Where a user's menu opens from, and what it is told there (spec §3.2 (e)): the member
//! list (`MemberListItem.tsx:117`: the guild and the channel), a message author's avatar
//! and name (`MessageAvatar.tsx`, `MessageUsername.tsx`: the message too, for "Report
//! message"), a user mention (`MentionRenderer.tsx`: the channel's guild only), and the
//! voice participant menu's rows about the person ("Mention" and "Message", #476; profile,
//! note, friends and blocking, #636), taken from the same builder (`flaxative_core::menus::user`).

use flaxative_core::App;
use flaxative_core::menus::{MenuItem, UserMenuContext};
use fluxer_proto::Snowflake;

/// The menu of `user_id` from a member list row: the selected guild and channel
/// (`MemberListItem.tsx`, `guildId`, `channelId`).
#[must_use]
pub fn member(app: &App, user_id: Snowflake) -> UserMenuContext {
    UserMenuContext {
        user_id,
        guild_id: app.ui.selected_guild,
        channel_id: app.ui.selected_channel,
        message: None,
    }
}

/// The menu of the author of `message_id` in `channel_id` (`MessageUsername.tsx:86-91`):
/// the channel's guild, the channel and the message.
#[must_use]
pub fn author(
    app: &App,
    user_id: Snowflake,
    channel_id: Snowflake,
    message_id: Snowflake,
) -> UserMenuContext {
    UserMenuContext {
        user_id,
        guild_id: guild_of(app, channel_id),
        channel_id: Some(channel_id),
        message: Some((channel_id, message_id)),
    }
}

/// The menu of a user mentioned in a message of `channel_id` (`MentionRenderer.tsx:170-176`:
/// only the guild, `channel?.guildId || SelectedGuild`).
#[must_use]
pub fn mention(app: &App, user_id: Snowflake, channel_id: Snowflake) -> UserMenuContext {
    UserMenuContext {
        user_id,
        guild_id: guild_of(app, channel_id).or(app.ui.selected_guild),
        channel_id: None,
        message: None,
    }
}

/// The guild of `channel_id`, if it is a guild channel the client knows.
fn guild_of(app: &App, channel_id: Snowflake) -> Option<Snowflake> {
    app.channels
        .by_id
        .get(&channel_id)
        .and_then(|channel| channel.guild_id)
}

/// The rows of `user_id`'s user menu that the voice participant menu shows
/// (`VoiceParticipantMenuData.tsx:463-678,1001-1175`): its first group, "View profile",
/// "Mention" while the focused channel takes messages, "Message" (or "Open DM" for a blocked
/// user), "Start voice call" and "Add note"; and its relationship rows, "Change friend
/// nickname", "Remove friend", "Accept friend request" and "Ignore friend request", "Add
/// friend", "Block" or "Unblock" (#636). Built by the user menu's builder with the focused
/// channel as its channel, in its order; "Friend request sent", which the original's
/// participant menu does not have, is left out.
#[must_use]
pub fn participant_rows(app: &App, user_id: Snowflake) -> Vec<MenuItem> {
    let channel_id = app.ui.selected_channel;
    let context = UserMenuContext {
        user_id,
        guild_id: channel_id.and_then(|channel_id| guild_of(app, channel_id)),
        channel_id,
        message: None,
    };
    flaxative_core::menus::user(app, context)
        .groups
        .into_iter()
        .flatten()
        .filter(|item| {
            matches!(
                item.id.as_str(),
                "view-profile"
                    | "mention"
                    | "message"
                    | "open-dm"
                    | "start-voice-call"
                    | "add-note"
                    | "change-friend-nickname"
                    | "remove-friend"
                    | "accept-friend-request"
                    | "ignore-friend-request"
                    | "add-friend"
                    | "block"
                    | "unblock"
            )
        })
        .collect()
}
