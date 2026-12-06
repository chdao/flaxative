//! Loading messages before a channel is opened (#1259), the two ways of the original:
//!
//! - **A rest on a channel row.** The pointer resting 220 ms on a row of the sidebar or the
//!   DM list loads the channel's newest page, once, so the channel opens at once and a DM
//!   gets its preview (`useChannelHoverPreload.ts:11,65`, on every channel row:
//!   `ChannelItem.tsx:224`, `DMListItem.tsx:196,490-491`; `Messages.preloadLatestPage`,
//!   `MessagingMessages.ts:625-643`). So does a sidebar thread row, and a guild icon for the
//!   channel a click on it would open (`GuildListItem.tsx`; `keynav::guild_open_channel`,
//!   #1323). Not while the gateway is not connected, nor for a
//!   channel the client does not know or one loaded or loading already
//!   (`shouldPreloadLatestPage`). Not either, unlike the original, which asks and lets the
//!   server refuse, for a channel without messages (a category, a forum, a link) or a guild
//!   channel the user cannot read (`VIEW_CHANNEL | READ_MESSAGE_HISTORY`). A channel only
//!   rested on is not loaded again on a reconnect (see `Messages::reload`).
//! - **The previews' preload.** While "DM message previews" is not "Never", the 1:1 DMs
//!   (the only rows with a preview) that have a last message but whose newest message is not
//!   known get it from `POST /users/@me/preload-messages`, as the original's DM list does in
//!   its mobile layout, where it shows every row's preview (`DirectMessageList.tsx:174-180`,
//!   `UserCommands.ts:375-381`). Asked once per gateway session (after `READY`, or when
//!   previews are turned on), the newest DMs first, [`PreloadMessagesRequest::MAX_CHANNELS`]
//!   per request, one request at a time, for at most the [`PREVIEW_BATCHES`] × 100 newest
//!   DMs. A DM asked for is not asked again until the next `READY`, and then only if its
//!   last message is newer than the one known. The original does this only in its mobile
//!   layout and only with at most 100 DMs; its desktop has a boot-state snapshot instead,
//!   which this client does not (a deviation, see the parity notes).
//!
//! Each preview request has a serial, carried back by its answer: after a reconnect the same
//! DMs are asked again, and an answer to the last session's request must not pass for the
//! new one's.

use std::collections::{HashSet, VecDeque};
use std::time::Duration;

use fluxer_proto::models::PreloadMessagesRequest;
use fluxer_proto::{ChannelType, Permissions, Snowflake};

use super::Messages;
use crate::channels::Channels;
use crate::effect::{ApiRequest, Effects};
use crate::event::{ApiResult, CoreEvent, UserAction};
use crate::guilds::Guilds;
use crate::ids::{EffectId, TimerId};

/// How long the pointer rests on a row before its channel loads
/// (`CHANNEL_HOVER_PRELOAD_DELAY_MS`, `useChannelHoverPreload.ts:11`).
pub const HOVER_REST: Duration = Duration::from_millis(220);

/// The most preview requests per gateway session: the 1000 newest DMs. The older ones get
/// theirs from a rest on their row.
pub const PREVIEW_BATCHES: usize = 10;

/// The state of both preloads.
#[derive(Clone, Debug, Default)]
pub(crate) struct Preload {
    /// The row the pointer rests on and the timer of its 220 ms.
    hover: Option<(Snowflake, TimerId)>,
    /// Channels loaded by a rest on their row and not opened since.
    rested: HashSet<Snowflake>,
    /// The batches of DMs waiting for their request.
    queue: VecDeque<Vec<Snowflake>>,
    /// The request on its way: its effect, its serial and the DMs it asks for.
    in_flight: Option<(EffectId, u64, Vec<Snowflake>)>,
    /// The serial of the last request sent.
    serial: u64,
    /// The DMs asked for or queued since the last `READY` (a queued DM leaves it when
    /// "Never" drops its batch).
    asked: HashSet<Snowflake>,
    /// A live `READY` was taken: the channels and their last messages are the server's.
    ready: bool,
}

impl Preload {
    /// A channel opened is no longer one only rested on.
    pub(crate) fn note_opened(&mut self, event: &CoreEvent) {
        let opened = match event {
            CoreEvent::User(
                UserAction::SelectChannel(channel_id)
                | UserAction::OpenThread(channel_id)
                | UserAction::ScrolledToOldest(channel_id)
                | UserAction::JumpToMessage { channel_id, .. }
                | UserAction::JumpToPresent(channel_id),
            ) => *channel_id,
            _ => return,
        };
        self.rested.remove(&opened);
    }

    /// The channels only rested on, forgotten.
    pub(crate) fn take_rested(&mut self) -> Vec<Snowflake> {
        let mut rested: Vec<Snowflake> = self.rested.drain().collect();
        rested.sort_unstable();
        rested
    }
}

/// What the preloads read of the rest of the store.
pub(crate) struct PreloadCtx<'a> {
    pub me: Snowflake,
    pub guilds: &'a Guilds,
    pub channels: &'a Channels,
    /// The gateway session is live (`GatewayConnection.isConnected`).
    pub connected: bool,
    /// "DM message previews" is not "Never", after the event.
    pub previews: bool,
    /// The same, before the event.
    pub previews_before: bool,
}

impl Messages {
    /// Both preloads; after the messages reducer and the settings, which decide whether
    /// previews are shown.
    pub(crate) fn reduce_preload(
        &mut self,
        event: &CoreEvent,
        ctx: &PreloadCtx<'_>,
        effects: &mut Effects<'_>,
    ) {
        match event {
            CoreEvent::User(UserAction::HoverChannelRow {
                channel_id,
                hovered: true,
            }) => {
                self.preload.hover = Some((*channel_id, effects.schedule(HOVER_REST)));
            }
            CoreEvent::User(UserAction::HoverChannelRow {
                channel_id,
                hovered: false,
            }) if self
                .preload
                .hover
                .is_some_and(|(hovered, _)| hovered == *channel_id) =>
            {
                self.preload.hover = None;
            }
            CoreEvent::Timer(timer) => {
                if let Some((channel_id, _)) = self.preload.hover.take_if(|(_, rest)| rest == timer)
                {
                    self.rested_on(channel_id, ctx, effects);
                }
            }
            CoreEvent::Gateway(fluxer_proto::GatewayEvent::Ready(_)) => {
                self.preload.ready = true;
                self.preload.asked.clear();
                self.preload.queue.clear();
                // An answer to a request of the last session is not waited for.
                self.preload.in_flight = None;
                self.preload.hover = None;
                if ctx.previews {
                    self.plan_previews(ctx, effects);
                }
            }
            CoreEvent::Api(ApiResult::PreloadedMessages { serial, messages }) => {
                let Some((_, _, asked)) = self
                    .preload
                    .in_flight
                    .take_if(|(_, sent, _)| sent == serial)
                else {
                    tracing::debug!("dropping preloaded messages nobody is waiting for");
                    return;
                };
                for (channel_id, message) in &messages.0 {
                    let Some(message) = message else { continue };
                    if !asked.contains(channel_id) || message.channel_id != *channel_id {
                        tracing::debug!(%channel_id, "skipping a preloaded message not asked for");
                        continue;
                    }
                    if self.wants_preview(*channel_id, message.id) {
                        self.keep_latest(message);
                    }
                }
                self.next_preview_batch(effects);
            }
            CoreEvent::EffectFailed { id, .. }
                if self
                    .preload
                    .in_flight
                    .as_ref()
                    .is_some_and(|(effect, _, _)| effect == id) =>
            {
                self.preload.in_flight = None;
                self.next_preview_batch(effects);
            }
            _ => {}
        }
        if !ctx.previews {
            // "Never": the batches left are not asked for, so turning previews on again
            // asks for them.
            for batch in self.preload.queue.drain(..) {
                for channel_id in batch {
                    self.preload.asked.remove(&channel_id);
                }
            }
        } else if !ctx.previews_before && self.preload.ready {
            self.plan_previews(ctx, effects);
        }
    }

    /// The pointer rested 220 ms on `channel_id`'s row: its newest page loads, unless the
    /// gateway is not connected or the channel is loaded or loading
    /// (`shouldPreloadLatestPage`), has no messages or cannot be read.
    fn rested_on(
        &mut self,
        channel_id: Snowflake,
        ctx: &PreloadCtx<'_>,
        effects: &mut Effects<'_>,
    ) {
        if !ctx.connected {
            return;
        }
        let Some(channel) = ctx.channels.by_id.get(&channel_id) else {
            return;
        };
        if !crate::chat::channel_kinds::has_messages(channel) {
            return;
        }
        if channel.guild_id.is_some()
            && !ctx
                .guilds
                .permissions_in(ctx.me, channel)
                .contains(Permissions::VIEW_CHANNEL | Permissions::READ_MESSAGE_HISTORY)
        {
            return;
        }
        let fresh = self
            .by_channel
            .get(&channel_id)
            .is_none_or(|loaded| !loaded.is_loaded() && loaded.loading.is_none());
        if fresh {
            self.open(channel_id, effects);
            self.preload.rested.insert(channel_id);
        }
    }

    /// Whether a DM still wants the message `newest` as its preview: its history does not
    /// reach the present and nothing as new is known on its own.
    fn wants_preview(&self, channel_id: Snowflake, newest: Snowflake) -> bool {
        let loaded = self.by_channel.get(&channel_id).is_some_and(|channel| {
            channel.loading.is_some() || (channel.is_loaded() && !channel.away_from_present)
        });
        !loaded
            && self
                .latest
                .get(&channel_id)
                .is_none_or(|known| known.id < newest)
    }

    /// Queues the DMs whose preview is missing, the newest first, and sends the first batch
    /// unless one is on its way.
    fn plan_previews(&mut self, ctx: &PreloadCtx<'_>, effects: &mut Effects<'_>) {
        let budget = (PREVIEW_BATCHES * PreloadMessagesRequest::MAX_CHANNELS)
            .saturating_sub(self.preload.asked.len());
        let mut wanted: Vec<(Snowflake, Snowflake)> = ctx
            .channels
            .by_id
            .values()
            .filter(|channel| channel.r#type == ChannelType::Dm)
            .filter_map(|channel| channel.last_message_id.map(|last| (last, channel.id)))
            .filter(|(last, id)| !self.preload.asked.contains(id) && self.wants_preview(*id, *last))
            .collect();
        wanted.sort_unstable_by(|a, b| b.cmp(a));
        wanted.truncate(budget);
        let wanted: Vec<Snowflake> = wanted.into_iter().map(|(_, id)| id).collect();
        self.preload.asked.extend(wanted.iter().copied());
        self.preload.queue.extend(
            wanted
                .chunks(PreloadMessagesRequest::MAX_CHANNELS)
                .map(<[Snowflake]>::to_vec),
        );
        if self.preload.in_flight.is_none() {
            self.next_preview_batch(effects);
        }
    }

    /// Sends the next batch, if any.
    fn next_preview_batch(&mut self, effects: &mut Effects<'_>) {
        if let Some(channels) = self.preload.queue.pop_front() {
            self.preload.serial += 1;
            let serial = self.preload.serial;
            let id = effects.api(ApiRequest::PreloadMessages {
                serial,
                channels: channels.clone(),
            });
            self.preload.in_flight = Some((id, serial, channels));
        }
    }
}
