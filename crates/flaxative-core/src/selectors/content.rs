//! The content of one message, as the message row draws it (Text chat spec §3.5, §9.3).
//!
//! Text chat 10 returns the typed parts as the message holds them; the tasks that render
//! them (attachments, embeds, stickers, reactions, forwards) refine the model: embeds
//! deduplicated, display settings applied, spoilers, media kinds.

use fluxer_proto::Reaction;
use fluxer_proto::models::{Attachment, Embed, MessageSnapshot, MessageThread, StickerItem};

use crate::app::App;
use crate::messages::MessageRecord;

/// What a message row shows besides the author and the time.
#[derive(Clone, Debug, PartialEq)]
pub struct ContentModel {
    /// The Markdown text.
    pub text: String,
    pub attachments: Vec<Attachment>,
    pub embeds: Vec<Embed>,
    pub stickers: Vec<StickerItem>,
    pub reactions: Vec<Reaction>,
    /// A forward's snapshot(s).
    pub snapshots: Vec<MessageSnapshot>,
    /// The thread started from this message.
    pub thread: Option<MessageThread>,
    /// "(edited)".
    pub edited: bool,
}

/// The parts of `record`'s message, for its row.
#[must_use]
pub fn message_content(_app: &App, record: &MessageRecord) -> ContentModel {
    let message = &record.message;
    ContentModel {
        text: message.content.clone(),
        attachments: message.attachments.clone(),
        embeds: message.embeds.clone(),
        stickers: message.sticker_items.clone(),
        reactions: message.reactions.clone(),
        snapshots: message.message_snapshots.clone(),
        thread: message.thread.clone(),
        edited: message.edited_timestamp.is_some(),
    }
}
