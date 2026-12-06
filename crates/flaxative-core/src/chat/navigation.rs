//! Jumps, highlights and read markers (Text chat spec §6.2 "Navigation and read", #60).
//!
//! - **Jump**: `UserAction::JumpToMessage` highlights the message for [`HIGHLIGHT`] once it
//!   is shown: at once when it is loaded, else when the page around it arrives (the
//!   messages domain asks for it). "Jump to present" ends the jump.
//! - **New-messages marker**: when a channel is opened while it is unread, its marker is the
//!   read state's last read message; it stays while the channel is open, also once the
//!   channel is read. "Mark as unread" moves it before the message marked.
//! - **Auto-ack**: the UI reports whether each list is at its bottom
//!   (`UserAction::ViewportAtBottom`); `Navigation::should_ack` says whether the shown
//!   channel is being read, as the original's `shouldAutoAck`: the channel shown, the window
//!   focused, nothing covering the list (the settings screen, which replaces the main view,
//!   or the lightbox: the original's `blockingModalOpen`/`textChatVisible`), the list at the
//!   bottom of a run that reaches the newest message, and no manual "Mark as unread" since
//!   it was opened. The read state acts on it after every event.
//! - **History** (Daily use 20): [`ChannelHistory`] keeps the channels viewed for Alt+←/→,
//!   as the original's `SelectedChannel.viewedChannelHistory`: a new view drops what was
//!   ahead, the same channel twice in a row is one entry, at most
//!   [`VIEWED_CHANNEL_HISTORY_LIMIT`]. It is not persisted.

use std::collections::HashMap;
use std::time::Duration;

use fluxer_proto::{GatewayEvent, Snowflake, Timestamp};

use super::media::MediaPlayback;
use super::{ChatCtx, Effects};
use crate::app::App;
use crate::event::{ApiResult, CoreEvent, Dir, UserAction};
use crate::ids::TimerId;
use crate::messages::{MessageState, Messages};
use crate::read_state::has_unread_messages;
use crate::ui::UiState;

/// How long a message jumped to stays highlighted (spec §6.2).
pub const HIGHLIGHT: Duration = Duration::from_millis(2000);

/// Channels the back/forward history keeps (`VIEWED_CHANNEL_HISTORY_LIMIT` of
/// `SelectedChannel.ts`).
pub const VIEWED_CHANNEL_HISTORY_LIMIT: usize = 50;

/// Where the message lists are.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Navigation {
    /// The message last jumped to, highlighted until its timer fires.
    pub jump: Option<JumpTarget>,
    /// The new-messages marker of each channel: the last message read when it was opened.
    pub markers: HashMap<Snowflake, Snowflake>,
    /// Whether each channel's list is scrolled to its newest message, as the UI reports.
    pub at_bottom: HashMap<Snowflake, bool>,
    /// The channel marked unread by hand since it was opened: it is not acked until another
    /// channel is opened (the original's `manualAck`).
    pub manual_unread: Option<Snowflake>,
    /// A "Mark as unread" the read state has yet to apply: (channel, new last read message).
    pending_unread: Option<(Snowflake, Snowflake)>,
    /// The channels viewed, for Alt+←/→ (Daily use 20).
    pub history: ChannelHistory,
}

/// The channels viewed, oldest first, and where Alt+←/→ stands in them
/// (`SelectedChannel.viewedChannelHistory`, `viewedChannelHistoryIndex`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChannelHistory {
    entries: Vec<HistoryEntry>,
    /// The entry shown; `None` before the first view.
    index: Option<usize>,
}

/// A channel viewed and the guild it was viewed in (`None`: the DMs).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HistoryEntry {
    pub guild_id: Option<Snowflake>,
    pub channel_id: Snowflake,
}

impl ChannelHistory {
    /// The entries, oldest first.
    #[must_use]
    pub fn entries(&self) -> &[HistoryEntry] {
        &self.entries
    }

    /// `recordViewedChannel`: a view of `channel_id` in `guild_id`. Nothing when it is the
    /// entry shown (a move through the history arriving); otherwise what was ahead is
    /// dropped and the oldest entries go past [`VIEWED_CHANNEL_HISTORY_LIMIT`].
    pub(crate) fn record(&mut self, guild_id: Option<Snowflake>, channel_id: Snowflake) {
        let entry = HistoryEntry {
            guild_id,
            channel_id,
        };
        if let Some(index) = self.index {
            if self.entries.get(index) == Some(&entry) {
                return;
            }
            self.entries.truncate(index + 1);
        }
        self.entries.push(entry);
        if self.entries.len() > VIEWED_CHANNEL_HISTORY_LIMIT {
            let excess = self.entries.len() - VIEWED_CHANNEL_HISTORY_LIMIT;
            self.entries.drain(..excess);
        }
        self.index = Some(self.entries.len() - 1);
    }

    /// `navigateViewedChannelHistory`: the next entry in `dir` that `navigable` accepts, with
    /// its index; `None` when there is none.
    pub(crate) fn step(
        &self,
        dir: Dir,
        navigable: impl Fn(&HistoryEntry) -> bool,
    ) -> Option<(usize, HistoryEntry)> {
        let mut index = self.index?;
        loop {
            index = match dir {
                Dir::Previous => index.checked_sub(1)?,
                Dir::Next => index + 1,
            };
            let entry = self.entries.get(index)?;
            if navigable(entry) {
                return Some((index, *entry));
            }
        }
    }

    /// The entry shown, with its index; `None` before the first view.
    pub(crate) fn current(&self) -> Option<(usize, HistoryEntry)> {
        let index = self.index?;
        self.entries.get(index).map(|entry| (index, *entry))
    }

    /// Makes entry `index` (from [`step`](Self::step)) the one shown.
    pub(crate) fn move_to(&mut self, index: usize) {
        if index < self.entries.len() {
            self.index = Some(index);
        }
    }
}

/// A message jumped to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JumpTarget {
    pub channel_id: Snowflake,
    pub message_id: Snowflake,
    /// Ends the highlight (2000 ms); `None` until the message is shown.
    pub highlight: Option<TimerId>,
}

impl Navigation {
    pub(crate) fn reduce(
        &mut self,
        event: &CoreEvent,
        ctx: &ChatCtx<'_>,
        effects: &mut Effects<'_>,
    ) {
        match event {
            CoreEvent::User(action) => self.on_action(action, ctx, effects),
            CoreEvent::Api(ApiResult::MessagesAround { channel_id, .. }) => {
                if self
                    .jump
                    .is_some_and(|jump| jump.channel_id == *channel_id && jump.highlight.is_none())
                {
                    self.highlight_if_shown(ctx.messages, effects);
                }
            }
            CoreEvent::Timer(id) => {
                if self.jump.is_some_and(|jump| jump.highlight == Some(*id)) {
                    self.jump = None;
                }
            }
            CoreEvent::Gateway(GatewayEvent::ChannelDelete(channel)) => {
                self.markers.remove(&channel.id);
                self.at_bottom.remove(&channel.id);
                if self.jump.is_some_and(|jump| jump.channel_id == channel.id) {
                    self.jump = None;
                }
                if self.manual_unread == Some(channel.id) {
                    self.manual_unread = None;
                }
            }
            _ => {}
        }
    }

    fn on_action(&mut self, action: &UserAction, ctx: &ChatCtx<'_>, effects: &mut Effects<'_>) {
        match action {
            UserAction::SelectChannel(channel_id) => self.open(*channel_id, ctx),
            UserAction::ViewportAtBottom {
                channel_id,
                at_bottom,
            } => {
                self.at_bottom.insert(*channel_id, *at_bottom);
            }
            UserAction::MarkUnread {
                channel_id,
                message_id,
            } => self.mark_unread(*channel_id, *message_id, ctx.messages),
            UserAction::JumpToMessage {
                channel_id,
                message_id,
            } => {
                self.jump = Some(JumpTarget {
                    channel_id: *channel_id,
                    message_id: *message_id,
                    highlight: None,
                });
                self.highlight_if_shown(ctx.messages, effects);
            }
            UserAction::JumpToPresent(channel_id)
                if self.jump.is_some_and(|jump| jump.channel_id == *channel_id) =>
            {
                self.jump = None;
            }
            _ => {}
        }
    }

    /// The channel is opened: its marker is where the user had read to, if it is unread.
    fn open(&mut self, channel_id: Snowflake, ctx: &ChatCtx<'_>) {
        if self.manual_unread != Some(channel_id) {
            self.manual_unread = None;
        }
        let newest = ctx
            .channels
            .by_id
            .get(&channel_id)
            .and_then(|channel| channel.last_message_id);
        let last_read = ctx
            .read_state
            .by_channel
            .get(&channel_id)
            .and_then(|state| state.last_message_id);
        match (last_read, newest) {
            (Some(read), Some(newest)) if read < newest => {
                self.markers.insert(channel_id, read);
            }
            _ => {
                self.markers.remove(&channel_id);
            }
        }
    }

    /// "Mark as unread": the message before the one marked becomes the last read one, as
    /// the original's `markAsUnread` (`previousReadableMessageId`); nothing happens when no
    /// loaded message precedes it. The request itself (`ApiRequest::AckManual`) is the
    /// message actions' (Text chat 15).
    fn mark_unread(&mut self, channel_id: Snowflake, message_id: Snowflake, messages: &Messages) {
        let Some(previous) = messages.by_channel.get(&channel_id).and_then(|channel| {
            channel
                .items
                .range(..message_id)
                .rev()
                .find(|(_, record)| record.state == MessageState::Sent)
                .map(|(id, _)| *id)
        }) else {
            return;
        };
        self.markers.insert(channel_id, previous);
        self.manual_unread = Some(channel_id);
        self.pending_unread = Some((channel_id, previous));
    }

    /// Starts the highlight of the message jumped to when it is loaded.
    fn highlight_if_shown(&mut self, messages: &Messages, effects: &mut Effects<'_>) {
        let Some(jump) = self.jump.as_mut() else {
            return;
        };
        let loaded = messages
            .by_channel
            .get(&jump.channel_id)
            .is_some_and(|channel| channel.items.contains_key(&jump.message_id));
        if loaded {
            jump.highlight = Some(effects.schedule(HIGHLIGHT));
        }
    }

    /// The "Mark as unread" the read state has to apply, once.
    pub(crate) fn take_pending_unread(&mut self) -> Option<(Snowflake, Snowflake)> {
        self.pending_unread.take()
    }

    /// The channel being read, if any: it is selected, the window is focused, neither the
    /// settings screen nor the lightbox covers its list, the list is at the bottom of a run
    /// that reaches the newest message, and it was not marked unread by hand since it was
    /// opened.
    pub(crate) fn being_read(
        &self,
        (ui, window_focused): (&UiState, bool),
        media: &MediaPlayback,
        messages: &Messages,
    ) -> Option<Snowflake> {
        let channel_id = ui.selected_channel?;
        if !window_focused
            || ui.settings.is_some()
            || media.lightbox.is_some()
            || self.manual_unread == Some(channel_id)
            || self.at_bottom.get(&channel_id) != Some(&true)
        {
            return None;
        }
        let channel = messages.by_channel.get(&channel_id)?;
        let at_present =
            channel.is_loaded() && !channel.away_from_present && channel.loading_around.is_none();
        at_present.then_some(channel_id)
    }
}

/// The "N new messages since …" bar over a channel's list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NewMessagesBar {
    /// Loaded messages after the last read one.
    pub count: usize,
    /// When the first of them was sent.
    pub since: Timestamp,
}

/// The new-messages bar of `channel`: shown while the channel is unread, as the original's
/// `unreadCount > 0` (whether or not it had a marker when opened), counting the loaded
/// messages after the read state's last read one (all of them when it has none). `None`
/// when there is nothing to count.
#[must_use]
pub fn new_messages_bar(app: &App, channel: Snowflake) -> Option<NewMessagesBar> {
    if !has_unread_messages(app, channel) {
        return None;
    }
    let last_read = app
        .read_state
        .by_channel
        .get(&channel)
        .and_then(|state| state.last_message_id);
    let messages = app.messages.by_channel.get(&channel)?;
    let mut after = messages
        .items
        .iter()
        .filter(|(id, record)| Some(**id) > last_read && record.state == MessageState::Sent);
    let (_, first) = after.next()?;
    Some(NewMessagesBar {
        count: 1 + after.count(),
        since: first.message.timestamp,
    })
}

/// Whether `channel` shows "Jump to present": its loaded history does not reach the newest
/// message.
#[must_use]
pub fn jump_to_present(app: &App, channel: Snowflake) -> bool {
    app.messages
        .by_channel
        .get(&channel)
        .is_some_and(|messages| messages.is_loaded() && messages.away_from_present)
}

/// The message the list of `channel` brings to its middle (the original's `jumpFixTarget`,
/// #848): the message jumped to, once it is shown, with a ticket that tells this jump from
/// an earlier one to the same message (the highlight's timer, new for every jump).
#[must_use]
pub fn reveal(app: &App, channel: Snowflake) -> Option<(Snowflake, u64)> {
    let jump = app.chat.nav.jump?;
    let ticket = jump.highlight?;
    (jump.channel_id == channel).then_some((jump.message_id, ticket.0))
}

/// Whether `message` of `channel` is highlighted after a jump.
#[must_use]
pub fn is_highlighted(app: &App, channel: Snowflake, message: Snowflake) -> bool {
    app.chat.nav.jump.is_some_and(|jump| {
        jump.channel_id == channel && jump.message_id == message && jump.highlight.is_some()
    })
}
