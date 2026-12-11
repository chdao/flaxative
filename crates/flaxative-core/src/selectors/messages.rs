//! The message list as the view shows it: day separators, grouped messages, the
//! new-messages divider, the message jumped to and the groups of messages from blocked
//! users.

use flaxative_i18n::tf;
use fluxer_proto::{Message, MessageFlags, MessageType, Snowflake, Timestamp};
use time::{Date, UtcOffset};

use crate::app::App;
use crate::chat::navigation::is_highlighted;
use crate::messages::MessageRecord;
use crate::notif_settings::is_blocked;

/// Messages of one author closer together than this are shown as one group
/// (`fork:fluxer_app/src/features/messaging/utils/MessageGroupingUtils.ts`).
const GROUP_WINDOW_MILLIS: i64 = 7 * 60 * 1000;

/// One row of a channel's message list.
#[derive(Clone, Debug, PartialEq)]
pub enum TimelineItem<'a> {
    /// The messages after this one were sent on this day.
    DaySeparator(Date),
    /// The new-messages divider: the messages after it arrived since the user last read
    /// the channel (Text chat spec §6.2 "Navigation and read").
    NewMessagesMarker,
    Message {
        record: &'a MessageRecord,
        /// Shown without avatar and name, under the previous message.
        grouped_with_previous: bool,
        /// The message jumped to, lit up for 2000 ms.
        highlighted: bool,
    },
}

/// The loaded messages of `channel`, oldest first, with a separator before the first message
/// of every day in the system's time zone ([`App::utc_offset`]). Empty for a channel that is
/// not loaded.
///
/// A message is grouped with the previous one when both are by the same author, on the same
/// day and at most seven minutes apart, the previous one is not a system message, and the
/// message itself is a plain one (not a reply, not a system message), and turning
/// notifications off (or back on with a mention) did not start a new group.
///
/// The new-messages divider sits before the first message after the channel's marker, when
/// a message up to the marker is loaded before it (after the day separator when both fall
/// there, as the original merges them); it does not break a group.
#[must_use]
pub fn timeline(app: &App, channel: Snowflake) -> Vec<TimelineItem<'_>> {
    timeline_with_offset(app, channel, app.utc_offset())
}

/// [`timeline`] with days as they are `offset` away from UTC.
#[must_use]
pub fn timeline_with_offset(
    app: &App,
    channel: Snowflake,
    offset: UtcOffset,
) -> Vec<TimelineItem<'_>> {
    build(app, channel, offset, false)
        .into_iter()
        .filter_map(|item| match item {
            MessageListItem::DaySeparator(day) => Some(TimelineItem::DaySeparator(day)),
            MessageListItem::NewMessagesMarker => Some(TimelineItem::NewMessagesMarker),
            MessageListItem::Message {
                record,
                grouped_with_previous,
                highlighted,
            } => Some(TimelineItem::Message {
                record,
                grouped_with_previous,
                highlighted,
            }),
            // Not built without collapsing.
            MessageListItem::BlockedGroup { .. } => None,
        })
        .collect()
}

/// One row of a channel's message list with the messages of blocked users collapsed
/// ([`message_list`], Daily use 22b).
#[derive(Clone, Debug, PartialEq)]
pub enum MessageListItem<'a> {
    /// The messages after this one were sent on this day.
    DaySeparator(Date),
    /// The new-messages divider.
    NewMessagesMarker,
    Message {
        record: &'a MessageRecord,
        /// Shown without avatar and name, under the previous message.
        grouped_with_previous: bool,
        /// The message jumped to, lit up for 2000 ms.
        highlighted: bool,
    },
    /// Consecutive messages from blocked users, shown as one row "{count} blocked
    /// messages" ([`blocked_group_label`]) that reveals them on click
    /// (`UserAction::RevealBlockedGroup`). Revealed, the group's messages follow it.
    BlockedGroup {
        /// The group's first message: its key, and what the row's click reveals.
        first_id: Snowflake,
        /// How many messages it holds.
        count: usize,
        revealed: bool,
    },
}

/// "{count} blocked message(s)" (`BLOCKED_MESSAGES_DESCRIPTOR`,
/// `feat/channel/components/BlockedMessageGroups.tsx:28-32`).
#[must_use]
pub fn blocked_group_label(count: usize) -> String {
    tf!(
        "{count, plural, one {# blocked message} other {# blocked messages}}",
        count = count
    )
}

/// The message list of `channel`: [`timeline`] with the messages of blocked users collapsed,
/// as the original's `createChannelStream`
/// (`feat/messaging/utils/MessageGroupingUtils.ts:97-104,157-260`):
///
/// - consecutive user messages (plain or replies) whose authors the user blocked form one
///   [`MessageListItem::BlockedGroup`]; a message of anyone else and a day separator end it;
/// - one group of a channel is revealed at a time: the one holding
///   `ui.revealed_blocked[channel]`, which the row's click and a jump set (a jump to a
///   message inside a group opens it); revealed, its messages follow its row, grouped among
///   themselves;
/// - the message after a group starts a new group of messages;
/// - when the first unread message is inside a group, the new-messages divider comes before
///   the group's row, unless the group is revealed and that message is not its first: then
///   it comes before that message, inside the group.
///
/// With "Hide messages from blocked users" (`[chat] hide_blocked_messages`, Settings spec
/// §12) those messages are dropped instead, before anything else looks at them
/// (`MessageGroupingUtils.ts:171`): no row, no day separator for a day of only them, and the
/// messages around them group as if they were not there. The message jumped to stays (the
/// original's `jumpDestinationId`): the one `chat.nav.jump` names, or the one a jump opened
/// (`ui.revealed_blocked`, which outlives the highlight), shown as its own open group.
#[must_use]
pub fn message_list(app: &App, channel: Snowflake) -> Vec<MessageListItem<'_>> {
    message_list_with_offset(app, channel, app.utc_offset())
}

/// [`message_list`] with days as they are `offset` away from UTC.
#[must_use]
pub fn message_list_with_offset(
    app: &App,
    channel: Snowflake,
    offset: UtcOffset,
) -> Vec<MessageListItem<'_>> {
    build(app, channel, offset, true)
}

/// The rows of `channel`; `collapse_blocked` folds the messages of blocked users into groups.
fn build(
    app: &App,
    channel: Snowflake,
    offset: UtcOffset,
    collapse_blocked: bool,
) -> Vec<MessageListItem<'_>> {
    let Some(messages) = app.messages.by_channel.get(&channel) else {
        return Vec::new();
    };
    let marker = app.chat.nav.markers.get(&channel).copied();
    // The divider needs a message read before it: above the oldest loaded one it would say
    // nothing ("Jump to present" and the new-messages bar say it instead).
    let mut marker_due =
        marker.is_some_and(|marker| messages.items.range(..=marker).next().is_some());
    let unread = |message: &Message| marker.is_some_and(|marker| message.id > marker);
    let blocked = |message: &Message| {
        collapse_blocked
            && matches!(message.r#type, MessageType::Default | MessageType::Reply)
            && is_blocked(app, message.author.id)
    };
    let revealed_anchor = app.ui.revealed_blocked.get(&channel).copied();
    let hide = collapse_blocked
        && app
            .machine
            .settings
            .as_ref()
            .is_some_and(|settings| settings.chat_local.hide_blocked_messages);
    let jump_target = |message: &Message| {
        revealed_anchor == Some(message.id)
            || app
                .chat
                .nav
                .jump
                .is_some_and(|jump| jump.channel_id == channel && jump.message_id == message.id)
    };
    let hidden = |message: &Message| hide && blocked(message) && !jump_target(message);
    let records: Vec<&MessageRecord> = messages.items.values().collect();
    let mut items = Vec::with_capacity(records.len() + 2);
    let mut previous_day: Option<Date> = None;
    // The message the next one may be grouped with; none after a group of blocked ones.
    let mut previous: Option<&Message> = None;
    let mut index = 0;
    while let Some(record) = records.get(index) {
        let message = &record.message;
        if hidden(message) {
            index += 1;
            continue;
        }
        let day = day_of(message.timestamp, offset);
        let same_day = previous_day == Some(day);
        if !same_day {
            items.push(MessageListItem::DaySeparator(day));
            previous = None;
        }
        previous_day = Some(day);

        if blocked(message) {
            let len = records[index..]
                .iter()
                .take_while(|record| {
                    blocked(&record.message)
                        && !hidden(&record.message)
                        && day_of(record.message.timestamp, offset) == day
                })
                .count();
            let group = &records[index..index + len];
            let revealed = revealed_anchor
                .is_some_and(|anchor| group.iter().any(|record| record.message.id == anchor));
            let unread_at = if marker_due {
                group.iter().position(|record| unread(&record.message))
            } else {
                None
            };
            if unread_at.is_some() {
                marker_due = false;
            }
            if unread_at == Some(0) || (unread_at.is_some() && !revealed) {
                items.push(MessageListItem::NewMessagesMarker);
            }
            items.push(MessageListItem::BlockedGroup {
                first_id: message.id,
                count: len,
                revealed,
            });
            if revealed {
                let mut inside: Option<&Message> = None;
                for (at, record) in group.iter().enumerate() {
                    if at > 0 && unread_at == Some(at) {
                        items.push(MessageListItem::NewMessagesMarker);
                    }
                    let grouped =
                        inside.is_some_and(|previous| continues_group(previous, &record.message));
                    items.push(MessageListItem::Message {
                        record,
                        grouped_with_previous: grouped,
                        highlighted: is_highlighted(app, channel, record.message.id),
                    });
                    inside = Some(&record.message);
                }
            }
            previous = None;
            index += len;
            continue;
        }

        if marker_due && unread(message) {
            items.push(MessageListItem::NewMessagesMarker);
            marker_due = false;
        }
        // The divider does not break a group, as the original's `ChannelStreamUtils`.
        let grouped_with_previous =
            previous.is_some_and(|previous| continues_group(previous, message));
        items.push(MessageListItem::Message {
            record,
            grouped_with_previous,
            highlighted: is_highlighted(app, channel, message.id),
        });
        previous = Some(message);
        index += 1;
    }
    items
}

fn day_of(timestamp: Timestamp, offset: UtcOffset) -> Date {
    let utc = timestamp.as_offset_date_time();
    // At the very edge of the representable range the shifted time does not exist.
    utc.checked_to_offset(offset).unwrap_or(utc).date()
}

fn continues_group(previous: &Message, message: &Message) -> bool {
    let previous_by_user = matches!(previous.r#type, MessageType::Default | MessageType::Reply);
    let plain = message.r#type == MessageType::Default && message.message_reference.is_none();
    let apart = message
        .timestamp
        .unix_millis()
        .saturating_sub(previous.timestamp.unix_millis());
    previous_by_user
        && plain
        && previous.author.id == message.author.id
        && apart <= GROUP_WINDOW_MILLIS
        && !notifications_change_starts_group(previous, message)
}

/// `MessageGroupingUtils.ts:77-89`: a message sent with notifications suppressed after one
/// sent without starts a group; the way back does only when the message mentions someone.
fn notifications_change_starts_group(previous: &Message, message: &Message) -> bool {
    let silent = |message: &Message| {
        MessageFlags::from_bits_retain(message.flags).contains(MessageFlags::SUPPRESS_NOTIFICATIONS)
    };
    match (silent(previous), silent(message)) {
        (false, true) => true,
        (true, false) => {
            !message.mentions.is_empty()
                || !message.mention_roles.is_empty()
                || message.mention_everyone
        }
        _ => false,
    }
}
