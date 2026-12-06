//! The row of a group of messages from blocked users (Daily use 37b; the fork's
//! `feat/channel/components/BlockedMessageGroups.{tsx,module.css}`): "{count} blocked
//! messages" centred on `--background-secondary` across the list, a click reveals the group's
//! messages under it and a second click hides them again.
//!
//! The core decides the groups (`flaxative_core::selectors::message_list`,
//! `MessageListItem::BlockedGroup`); the click is `UserAction::RevealBlockedGroup`.
//!
//! Revealed, the group's messages sit on the same shaded background as the row (#601: the
//! original's `.container` wraps the toggle and the revealed `.content`, `padding: 0.5rem
//! 0`): [`revealed_rows`] names the rows inside a revealed group, [`shade`] draws one.

use std::collections::HashMap;

use flaxative_core::selectors::{MessageListItem, blocked_group_label};
use fluxer_proto::Snowflake;
use iced::widget::{button, container, text};
use iced::{Center, Fill, Padding, Pixels};

use crate::Element;
use crate::theme::Theme;
use crate::theme::fonts::FONT_SANS_MEDIUM;

/// `.toggle { font-size: 0.75rem }`.
const LABEL_SIZE: f32 = 12.0;
/// The label's line: the web's `line-height: normal` of a 12 px label.
const LABEL_LINE_HEIGHT: f32 = 16.0;
/// `.toggle { padding: 0.25rem 1rem }`.
const PADDING_Y: f32 = 4.0;
const PADDING_X: f32 = 16.0;

/// How high the row is.
pub const HEIGHT: f32 = PADDING_Y * 2.0 + LABEL_LINE_HEIGHT;
/// `.content { padding: 0.5rem 0 }`: above the first revealed message, under the last.
pub const CONTENT_PADDING_Y: f32 = 8.0;

/// Where a row inside a revealed group is: the content's padding goes above the first and
/// under the last.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Edge {
    pub first: bool,
    pub last: bool,
}

impl Edge {
    /// The content's padding of a row at this edge.
    #[must_use]
    pub fn padding(self) -> Padding {
        Padding {
            top: if self.first { CONTENT_PADDING_Y } else { 0.0 },
            bottom: if self.last { CONTENT_PADDING_Y } else { 0.0 },
            ..Padding::ZERO
        }
    }

    /// How much higher the padding makes the row.
    #[must_use]
    pub fn extra_height(self) -> f32 {
        let padding = self.padding();
        padding.top + padding.bottom
    }
}

/// The rows inside revealed groups: the messages by id, and whether the new-messages divider
/// is inside one (the core puts it before an unread message inside a revealed group).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RevealedRows {
    pub messages: HashMap<Snowflake, Edge>,
    pub divider: Option<Edge>,
}

impl RevealedRows {
    /// Where `item` is in a revealed group, if it is in one.
    #[must_use]
    pub fn edge(&self, item: &MessageListItem<'_>) -> Option<Edge> {
        match item {
            MessageListItem::Message { record, .. } => {
                self.messages.get(&record.message.id).copied()
            }
            MessageListItem::NewMessagesMarker => self.divider,
            MessageListItem::DaySeparator(_) | MessageListItem::BlockedGroup { .. } => None,
        }
    }
}

/// The rows of `items` inside a revealed group: the `count` messages after a revealed
/// [`MessageListItem::BlockedGroup`] row, and the divider among them.
#[must_use]
pub fn revealed_rows(items: &[MessageListItem<'_>]) -> RevealedRows {
    let mut rows = RevealedRows::default();
    let mut at = 0;
    while let Some(item) = items.get(at) {
        at += 1;
        let MessageListItem::BlockedGroup {
            count,
            revealed: true,
            ..
        } = item
        else {
            continue;
        };
        let mut left = *count;
        let mut first = true;
        while left > 0 {
            let Some(item) = items.get(at) else {
                break;
            };
            match item {
                MessageListItem::Message { record, .. } => {
                    left -= 1;
                    rows.messages.insert(
                        record.message.id,
                        Edge {
                            first,
                            last: left == 0,
                        },
                    );
                }
                MessageListItem::NewMessagesMarker => {
                    rows.divider = Some(Edge { first, last: false });
                }
                MessageListItem::DaySeparator(_) | MessageListItem::BlockedGroup { .. } => break,
            }
            first = false;
            at += 1;
        }
    }
    rows
}

/// `row`, a row inside a revealed group at `edge`, on the group's shaded background
/// (`--background-secondary`) with the content's padding.
pub fn shade<'a, Message: 'a>(row: Element<'a, Message>, edge: Edge) -> Element<'a, Message> {
    container(row)
        .width(Fill)
        .padding(edge.padding())
        .style(|theme: &Theme| container::Style {
            background: Some(theme.colors().background_secondary.into()),
            ..container::Style::default()
        })
        .into()
}

/// What the row shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlockedGroupView {
    /// The group's first message: what a click reveals.
    pub first_id: Snowflake,
    /// "1 blocked message", "{count} blocked messages".
    pub label: String,
    /// Its messages show under it.
    pub revealed: bool,
}

impl BlockedGroupView {
    /// The row of a group of `count` messages from `first_id` on.
    #[must_use]
    pub fn new(first_id: Snowflake, count: usize, revealed: bool) -> Self {
        Self {
            first_id,
            label: blocked_group_label(count),
            revealed,
        }
    }
}

/// The row; a click sends `on_press`.
pub fn view<'a, Message: Clone + 'a>(
    model: &BlockedGroupView,
    on_press: Message,
) -> Element<'a, Message> {
    let toggle = button(
        text(model.label.clone())
            .size(LABEL_SIZE)
            .line_height(Pixels(LABEL_LINE_HEIGHT))
            .font(FONT_SANS_MEDIUM)
            .width(Fill)
            .align_x(Center),
    )
    .width(Fill)
    .padding([PADDING_Y, PADDING_X])
    .on_press(on_press)
    .style(|theme: &Theme, status| {
        let colors = theme.colors();
        button::Style {
            background: None,
            // `.toggle { color: var(--text-primary-muted) }`, `:hover { color:
            // var(--text-secondary) }`.
            text_color: match status {
                button::Status::Hovered | button::Status::Pressed => colors.text_secondary,
                button::Status::Active | button::Status::Disabled => colors.text_primary_muted,
            },
            ..button::Style::default()
        }
    });
    container(toggle)
        .width(Fill)
        .style(|theme: &Theme| container::Style {
            background: Some(theme.colors().background_secondary.into()),
            ..container::Style::default()
        })
        .into()
}
