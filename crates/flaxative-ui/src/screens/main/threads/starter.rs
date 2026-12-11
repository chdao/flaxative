//! `ThreadStarterMessage`
//! (`fork:fluxer_app/src/features/threads/components/ThreadSystemMessages.{tsx,module.css}`):
//! the first message of a thread started from a message (`THREAD_STARTER_MESSAGE`, 21)
//! draws the parent's message in full, as the parent's list does, then an 8 px divider
//! (`<Divider spacing={8}>`). When the parent's message is gone: a 16 px `Trash` and
//! "Original message was deleted." in italic `--text-tertiary`, 0.5 × 1 rem padding. While
//! the message is being fetched nothing is drawn.

use flaxative_core::chat::thread_admin::StarterModel;
use flaxative_core::{App, MessageRecord, MessageState};
use flaxative_i18n::{msg, t};
use fluxer_proto::Message as ProtoMessage;
use iced::widget::{column, container, row, rule, svg, text};
use iced::{Center, Fill, Padding, Pixels};

use crate::Element;
use crate::theme::Theme;
use crate::theme::fonts::FONT_SANS_ITALIC;
use crate::theme::icons::{self, IconName};
use crate::widgets::message_row::{self, RowCtx};

/// `STARTER_MESSAGE_DELETED_DESCRIPTOR`.
pub const DELETED: &str = msg!("Original message was deleted.");
/// `<Divider spacing={8}>`: 8 px above and below the line.
const DIVIDER_SPACING: f32 = 8.0;
/// `.starterDeleted { padding: 0.5rem 1rem; gap: 0.5rem }`.
const DELETED_PADDING: Padding = Padding {
    top: 8.0,
    right: 16.0,
    bottom: 8.0,
    left: 16.0,
};
const TRASH: f32 = 16.0;
const DELETED_SIZE: f32 = 14.0;
const DELETED_LINE: f32 = 20.0;
/// The deleted state's height, for the list's estimate.
pub const DELETED_HEIGHT: f32 = DELETED_PADDING.top + DELETED_LINE + DELETED_PADDING.bottom;
/// What the divider adds under the parent's message.
pub const DIVIDER_HEIGHT: f32 = DIVIDER_SPACING * 2.0 + 1.0;

/// What `message` shows in place of itself, when it is a thread's starter.
#[must_use]
pub fn model(app: &App, message: &ProtoMessage) -> Option<StarterModel> {
    if !crate::widgets::message_content::system::is_thread_starter(message) {
        return None;
    }
    flaxative_core::selectors::thread_starter(app, message)
}

/// The parent's message as a record of the list.
#[must_use]
pub fn record(message: &ProtoMessage) -> MessageRecord {
    MessageRecord {
        message: message.clone(),
        state: MessageState::Sent,
    }
}

/// Draws the starter; `ctx` is the row context of the parent's message (its guild, the
/// clock, the media), with which its row is drawn as in the parent's list.
pub fn view<'a>(model: &StarterModel, ctx: &RowCtx<'_>) -> Element<'a, message_row::Message> {
    match model {
        StarterModel::Message(message) => {
            let row = message_row::view(&record(message), false, ctx);
            column![row, divider()].into()
        }
        StarterModel::Deleted => deleted(),
        StarterModel::Loading => iced::widget::space().height(0).into(),
    }
}

/// The deleted state.
pub fn deleted<'a, M: 'a>() -> Element<'a, M> {
    container(
        row![
            svg(icons::svg(IconName::Trash))
                .width(TRASH)
                .height(TRASH)
                .style(|theme: &Theme, _| svg::Style {
                    color: Some(theme.colors().text_tertiary),
                }),
            text(t(DELETED))
                .size(DELETED_SIZE)
                .line_height(Pixels(DELETED_LINE))
                .font(FONT_SANS_ITALIC)
                .style(|theme: &Theme| text::Style {
                    color: Some(theme.colors().text_tertiary),
                }),
        ]
        .spacing(8)
        .align_y(Center),
    )
    .width(Fill)
    .padding(DELETED_PADDING)
    .into()
}

/// `Divider`: a 1 px `--background-modifier-accent` line with 8 px around it, inset like the
/// message rows.
fn divider<'a, M: 'a>() -> Element<'a, M> {
    container(rule::horizontal(1).style(|theme: &Theme| rule::Style {
        color: theme.colors().background_modifier_accent,
        radius: 0.0.into(),
        fill_mode: rule::FillMode::Full,
        snap: true,
    }))
    .width(Fill)
    .padding(Padding {
        top: DIVIDER_SPACING,
        right: 16.0,
        bottom: DIVIDER_SPACING,
        left: 16.0,
    })
    .into()
}
