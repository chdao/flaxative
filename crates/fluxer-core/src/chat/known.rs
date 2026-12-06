//! A message the store knows besides the loaded history (#849): a pin of the pins popout, a
//! search result, a bookmark or a recent mention. The original hands those cards their own
//! message object, so its menu and its lightbox work on a message the channel has not
//! loaded; here the message menu ([`message_actions`](super::message_actions)), the actions
//! it sends and the lightbox ([`MediaPlayback`](super::MediaPlayback)) look the message up
//! with [`find`]: the loaded record first, else the listed copy, which the server has.

use fluxer_proto::{Message, Snowflake};

use super::{Chat, Inbox, Pins, Search};
use crate::app::App;
use crate::messages::{MessageState, Messages};

/// The lists of the chat state that carry whole messages.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Listed<'a> {
    pins: &'a Pins,
    search: &'a Search,
    inbox: &'a Inbox,
}

impl<'a> Listed<'a> {
    pub(crate) const fn new(pins: &'a Pins, search: &'a Search, inbox: &'a Inbox) -> Self {
        Self {
            pins,
            search,
            inbox,
        }
    }

    pub(crate) const fn of(chat: &'a Chat) -> Self {
        Self::new(&chat.pins, &chat.search, &chat.inbox)
    }

    /// `message_id` of `channel_id` in a pins list, the search results, the bookmarks or the
    /// recent mentions.
    pub(crate) fn message(
        self,
        channel_id: Snowflake,
        message_id: Snowflake,
    ) -> Option<&'a Message> {
        let pins = self
            .pins
            .by_channel
            .get(&channel_id)
            .into_iter()
            .flat_map(|list| list.items.iter().map(|pin| &pin.message));
        let results = self
            .search
            .results
            .iter()
            .flat_map(|results| results.messages.iter());
        let bookmarks = self
            .inbox
            .bookmarks
            .iter()
            .filter_map(|entry| entry.message.as_ref());
        pins.chain(results)
            .chain(bookmarks)
            .chain(self.inbox.mentions.iter())
            .find(|message| message.id == message_id && message.channel_id == channel_id)
    }
}

/// `message_id` of `channel_id` and whether the server has it: the loaded record, else a
/// listed copy (which the server sent, so [`MessageState::Sent`]).
pub(crate) fn find<'a>(
    messages: &'a Messages,
    listed: Listed<'a>,
    channel_id: Snowflake,
    message_id: Snowflake,
) -> Option<(MessageState, &'a Message)> {
    messages
        .by_channel
        .get(&channel_id)
        .and_then(|channel| channel.items.get(&message_id))
        .map(|record| (record.state, &record.message))
        .or_else(|| {
            listed
                .message(channel_id, message_id)
                .map(|message| (MessageState::Sent, message))
        })
}

/// [`find`] in `app`: the message a card or the lightbox shows, loaded or not.
#[must_use]
pub fn message(
    app: &App,
    channel_id: Snowflake,
    message_id: Snowflake,
) -> Option<(MessageState, &Message)> {
    find(&app.messages, Listed::of(&app.chat), channel_id, message_id)
}
