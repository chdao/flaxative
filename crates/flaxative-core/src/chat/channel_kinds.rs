//! What each channel type shows (Text chat spec §18.2 table, §18.4 "chat::channel_kinds").
//!
//! The message view is for the channels that have messages: text, announcement, voice (its
//! text chat), threads, DMs and personal notes. Forum and media channels show their posts,
//! a link channel opens its URL and a category shows nothing; for those the server refuses
//! `GET /channels/{id}/messages` (`MessageRequestService.ts:64`, `MessageHelpers.ts:491-494`),
//! so [`Messages`](crate::Messages) never asks.

use fluxer_proto::{Channel, ChannelType};

/// What the main view shows for a channel.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ChannelView {
    /// The message list and the composer (voice channels add the call surface).
    Messages,
    /// The forum view (spec §18.2.1).
    Forum,
    /// The media view (spec §18.2.2).
    Media,
    /// Nothing: the click opens the channel's URL (spec §18.2.3).
    Link,
    /// Nothing: a category, or a kind this client does not know.
    None,
}

/// What `channel` shows when it is selected.
#[must_use]
pub fn view_of(channel: &Channel) -> ChannelView {
    match channel.r#type {
        ChannelType::GuildText
        | ChannelType::Dm
        | ChannelType::GuildVoice
        | ChannelType::GroupDm
        | ChannelType::GuildAnnouncement
        | ChannelType::AnnouncementThread
        | ChannelType::PublicThread
        | ChannelType::PrivateThread
        | ChannelType::DmPersonalNotes => ChannelView::Messages,
        ChannelType::GuildForum => ChannelView::Forum,
        ChannelType::GuildMedia => ChannelView::Media,
        ChannelType::GuildLink => ChannelView::Link,
        ChannelType::GuildCategory | ChannelType::Unknown(_) => ChannelView::None,
    }
}

/// Whether `channel` has messages to load.
#[must_use]
pub fn has_messages(channel: &Channel) -> bool {
    view_of(channel) == ChannelView::Messages
}
