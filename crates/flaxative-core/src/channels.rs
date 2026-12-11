//! The channels domain: guild channels and DMs in one map, by id.
//!
//! Which guild a channel belongs to is its `guild_id` (`None` for DMs and group DMs); the
//! guild's own list of channel ids is kept by [`Guilds`](crate::Guilds).
//!
//! The recipients of a group DM follow `CHANNEL_RECIPIENT_ADD` and `CHANNEL_RECIPIENT_REMOVE`.

use std::collections::HashMap;

use flaxative_i18n::{msg, t};
use fluxer_proto::{Channel, ChannelType, GatewayEvent, GuildReadyData, Snowflake};

use crate::chat::Threads;
use crate::chat::threads::is_thread;

/// The original's type label of a channel (`ChannelUtils.getName`, `ChannelUtils.tsx`): what
/// it shows in place of the name of a channel that has none (Text chat spec §18.2, #479).
#[must_use]
pub fn type_label(channel: &Channel) -> &'static str {
    let nsfw = channel.nsfw;
    match channel.r#type {
        ChannelType::GuildVoice if nsfw => t(msg!("Voice (mature)")),
        ChannelType::GuildVoice => t(msg!("Voice")),
        ChannelType::GuildCategory => t(msg!("Category")),
        ChannelType::GuildLink if nsfw => t(msg!("Link (mature)")),
        ChannelType::GuildLink => t(msg!("Link")),
        ChannelType::GuildAnnouncement if nsfw => t(msg!("Announcement (mature)")),
        ChannelType::GuildAnnouncement => t(msg!("Announcement")),
        ChannelType::AnnouncementThread
        | ChannelType::PublicThread
        | ChannelType::PrivateThread => t(msg!("Thread")),
        ChannelType::GuildForum => t(msg!("Forum")),
        ChannelType::GuildMedia => t(msg!("Media")),
        _ if nsfw => t(msg!("Text (mature)")),
        _ => t(msg!("Text")),
    }
}

/// A channel's name, or its [`type_label`] when it has none (`channel.name?.trim() ||
/// ChannelUtils.getName(channel)`).
#[must_use]
pub fn name_or_type_label(channel: &Channel) -> String {
    channel
        .name
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| type_label(channel))
        .to_owned()
}

/// Every channel the client knows: guild channels (categories included) and DMs.
#[derive(Clone, Debug, Default)]
pub struct Channels {
    pub by_id: HashMap<Snowflake, Channel>,
}

impl Channels {
    pub(crate) fn clear(&mut self) {
        self.by_id.clear();
    }

    pub(crate) fn reduce(&mut self, event: &GatewayEvent) {
        match event {
            GatewayEvent::Ready(ready) => {
                self.by_id.clear();
                for data in &ready.guilds {
                    self.insert_guild_channels(data);
                }
                for channel in &ready.private_channels {
                    self.by_id.insert(channel.id, channel.clone());
                }
            }
            GatewayEvent::GuildCreate(data) | GatewayEvent::GuildSync(data) => {
                // An unavailable stub says nothing about the channels: keep what is known.
                if data.properties.is_some() {
                    self.remove_guild(data.id);
                    self.insert_guild_channels(data);
                }
            }
            GatewayEvent::GuildDelete { id, unavailable } => {
                if !*unavailable {
                    self.remove_guild(*id);
                }
            }
            GatewayEvent::ChannelCreate(channel) => {
                self.by_id.insert(channel.id, (**channel).clone());
            }
            GatewayEvent::ChannelUpdate(channel) => self.update(channel),
            GatewayEvent::ChannelUpdateBulk { channels } => {
                // A reorder made anywhere (`CHANNEL_UPDATE_BULK`): each as `CHANNEL_UPDATE`.
                for channel in channels {
                    self.update(channel);
                }
            }
            GatewayEvent::ChannelDelete(channel) => {
                self.by_id.remove(&channel.id);
            }
            GatewayEvent::ChannelRecipientAdd { channel_id, user } => {
                // A channel the client does not know is not created from this: the server
                // sends the group with `CHANNEL_CREATE` to someone who joins it.
                if let Some(channel) = self.by_id.get_mut(channel_id) {
                    match channel
                        .recipients
                        .iter_mut()
                        .find(|known| known.id == user.id)
                    {
                        Some(known) => *known = user.clone(),
                        None => channel.recipients.push(user.clone()),
                    }
                }
            }
            GatewayEvent::ChannelRecipientRemove { channel_id, user } => {
                if let Some(channel) = self.by_id.get_mut(channel_id) {
                    channel.recipients.retain(|known| known.id != user.id);
                }
            }
            GatewayEvent::ChannelPinsUpdate {
                channel_id,
                last_pin_timestamp,
                ..
            } => {
                if let Some(channel) = self.by_id.get_mut(channel_id) {
                    channel.last_pin_timestamp = *last_pin_timestamp;
                }
            }
            _ => {}
        }
    }

    /// Makes the thread channels those of [`Threads`] (Text chat 18), which decides which
    /// threads exist. A thread's newest message is the newer of the two, as message events
    /// move it here first.
    pub(crate) fn sync_threads(&mut self, threads: &Threads) {
        self.by_id
            .retain(|id, channel| !is_thread(channel.r#type) || threads.by_id.contains_key(id));
        for (id, thread) in &threads.by_id {
            let mut thread = thread.clone();
            if let Some(known) = self.by_id.get(id) {
                thread.last_message_id = thread.last_message_id.max(known.last_message_id);
            }
            self.by_id.insert(*id, thread);
        }
    }

    /// Replaces a channel with the server's. The last message moves with message events,
    /// not channel updates: an update that leaves it out must not make a channel with
    /// messages look empty.
    fn update(&mut self, channel: &Channel) {
        let mut channel = channel.clone();
        if channel.last_message_id.is_none() {
            channel.last_message_id = self
                .by_id
                .get(&channel.id)
                .and_then(|known| known.last_message_id);
        }
        self.by_id.insert(channel.id, channel);
    }

    fn insert_guild_channels(&mut self, data: &GuildReadyData) {
        for channel in &data.channels {
            let mut channel = channel.clone();
            // Inside a guild snapshot the guild is implied; `dm_list` relies on `guild_id`.
            channel.guild_id = Some(data.id);
            self.by_id.insert(channel.id, channel);
        }
    }

    fn remove_guild(&mut self, guild_id: Snowflake) {
        self.by_id
            .retain(|_, channel| channel.guild_id != Some(guild_id));
    }
}
