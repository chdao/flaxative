//! The message cards of the pins popout, the search results and the inbox answer as their
//! message does in its channel (`MessagePreviewContext.LIST_POPOUT`, #848, #849): their links,
//! mentions, author, pictures, embeds and spoilers, and (pins and search results) a right
//! click opens the message's menu.
//!
//! A card of a channel a message view shows (the selected channel, or the thread in the side
//! panel) goes to that view, as a click on its row would. A card of another channel (a search
//! result or an inbox entry from elsewhere) goes to the selected channel's view state with
//! the card's channel: what the view does with a row (a link, the lightbox, a reaction, a
//! revealed spoiler) then names the card's channel, and the screen's parts (the hover, the
//! players, the audio cards, the menus) take theirs as from any row.

use flaxative_core::{App, UserAction};
use fluxer_proto::Snowflake;
use iced::Point;

use super::{Message, attachment_event, attachment_event_is_screens, in_message_view, route};
use super::{message_actions, messages};
use crate::app::Local;
use crate::widgets::message_content::{attachments, embed, reactions};
use crate::widgets::{message_row, rich_text};

/// `event` of the card of `message_id` in `channel_id`.
pub(super) fn row(
    local: &mut Local,
    app: &App,
    (channel_id, message_id): (Snowflake, Snowflake),
    event: message_row::Message,
) -> Vec<UserAction> {
    let message = messages::row_message(channel_id, message_id, event);
    let shown = app.ui.selected_channel == Some(channel_id)
        || app.chat.threads.open_panel == Some(channel_id);
    if shown {
        return route(local, in_message_view(app, channel_id, message), app);
    }
    match message {
        // The screen's, whatever the row's channel: the hover, the players, the reaction
        // emoji that play while hovered, the author's menu (it names the channel).
        message @ (messages::Message::Hovered { .. }
        | messages::Message::OpenUserMenu { .. }
        | messages::Message::Reactions {
            event: reactions::Message::Hover { .. },
            ..
        }
        | messages::Message::Attachment {
            event: attachments::Message::Video(_),
            ..
        }
        | messages::Message::Embed {
            event: embed::Message::Video(_),
            ..
        }) => route(local, Message::Messages(message), app),
        messages::Message::Attachment { message, event }
            if attachment_event_is_screens(&event, true) =>
        {
            attachment_event(local, app, (channel_id, message), event)
        }
        messages::Message::RichText {
            event: rich_text::Message::UserMenu { user_id, position },
            ..
        } => route(
            local,
            Message::Messages(messages::Message::OpenUserMenu {
                user_id,
                channel_id,
                message: None,
                position,
            }),
            app,
        ),
        message => messages::update_in(&mut local.account.messages, message, app, channel_id),
    }
}

/// A right click at `position` on the card of `message_id` in `channel_id`: the message's
/// menu. It is the screen's, drawn over the popouts and the panels, and acts on the channel
/// and message it names.
pub(super) fn menu(
    local: &mut Local,
    app: &App,
    (channel_id, message_id): (Snowflake, Snowflake),
    position: Point,
) -> Vec<UserAction> {
    route(
        local,
        Message::Messages(messages::Message::Actions(
            message_actions::Message::OpenMenu {
                channel_id,
                message_id,
                position,
            },
        )),
        app,
    )
}
