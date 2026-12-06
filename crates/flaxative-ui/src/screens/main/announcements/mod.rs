//! Announcement channels (Text chat spec §18.2.4; `fork:fluxer_app/src/features/channel/`):
//! what the UI adds to the store's [`flaxative_core::chat::announcements`].
//!
//! - [`publish`]: "Publish" / the disabled "Published" in the hover bar and the context
//!   menu, at the original's position, and the strings of the publish confirm (the confirm
//!   itself is [`message_actions::confirm`](super::message_actions::confirm)'s; Shift skips
//!   it).
//! - [`nudge`]: `CrosspostPublishNudge`, under the user's newest unpublished message.
//! - [`follow`]: the header's "Follow" button and the "Follow this channel" modal with its
//!   "Community" and "Channel" pickers.
//! - [`crosspost_card`]: the crossposted copies in the channels that follow: the
//!   "Community" badge, the source-deleted text and `CrosspostCommunityCard`, the popout a
//!   click on a copy's author opens.
//!
//! [`State`] is the view state (the open modal, the open card); [`update`] turns a
//! [`Message`] into the `UserAction`s the store understands.

pub mod crosspost_card;
pub mod follow;
pub mod nudge;
pub mod publish;

use flaxative_core::{App, UserAction};
use fluxer_proto::Snowflake;
use iced::Rectangle;

/// The view state of the announcement features.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    /// The "Follow this channel" modal, while it is open.
    pub follow: Option<follow::State>,
    /// The community card of a crossposted copy, while it is open.
    pub card: Option<crosspost_card::State>,
}

impl State {
    /// Closes the modal and the card (another channel opened).
    pub fn close_all(&mut self) {
        self.follow = None;
        self.card = None;
    }
}

/// What the user did with an announcement feature.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// Something happened on the publish nudge.
    Nudge(nudge::Message),
    /// The header's "Follow" was clicked on this announcement channel.
    OpenFollow(Snowflake),
    /// Something happened in the follow modal.
    Follow(follow::Message),
    /// The author of a crossposted copy was clicked at `bounds` (window coordinates).
    OpenCard {
        channel_id: Snowflake,
        message_id: Snowflake,
        bounds: Rectangle,
    },
    /// Something happened on the open community card.
    Card(crosspost_card::Message),
}

/// Applies `message` and says what the store is told. `shift` is whether Shift is held (it
/// skips the publish confirm, as the bar's and the menu's "Publish").
pub fn update(state: &mut State, message: Message, app: &App, shift: bool) -> Vec<UserAction> {
    match message {
        Message::Nudge(message) => nudge::update(message, shift),
        Message::OpenFollow(channel_id) => {
            if follow::shows_button(app, channel_id) {
                state.follow = Some(follow::State::new(channel_id));
            }
            Vec::new()
        }
        Message::Follow(message) => follow::update(&mut state.follow, message, app),
        Message::OpenCard {
            channel_id,
            message_id,
            bounds,
        } => {
            state.card =
                crosspost_card::model(app, channel_id, message_id).map(|_| crosspost_card::State {
                    channel_id,
                    message_id,
                    anchor: bounds,
                });
            Vec::new()
        }
        Message::Card(message) => crosspost_card::update(&mut state.card, message, app),
    }
}
