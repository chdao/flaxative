//! The pins popout and the inbox (bookmarks, recent mentions) (Text chat spec §3.7, §6.2
//! "Message actions").
//!
//! Pins are fetched when the popout opens, newest first, in pages of [`PINS_PAGE_SIZE`]; the
//! next page is asked for before the oldest `pinned_at` shown (the cursor is a time). Pins are
//! acked when the popout opens and the channel has pins newer than the read state's. Bookmarks
//! and recent mentions are fetched when their inbox tab first opens; bookmarks change with
//! `SAVED_MESSAGE_CREATE|DELETE`, as in the original, which does not add them optimistically.

use std::collections::HashMap;

use fluxer_proto::models::{MentionsQuery, PinnedMessage, PinsQuery, SavedMessage};
use fluxer_proto::{GatewayEvent, Message, Snowflake, Timestamp};

use super::port::InboxTab;
use super::state::ChatLimits;
use super::{ChatCtx, Effects};
use crate::effect::ApiRequest;
use crate::error::CoreError;
use crate::event::{ApiResult, CoreEvent, UserAction};
use crate::ids::EffectId;

/// Pins per page (`PIN_PAGE_SIZE` of the original's `ChannelPinsCommands.ts`; the server takes
/// 1–50).
pub const PINS_PAGE_SIZE: u8 = 25;
/// Bookmarks per page (`SAVED_MESSAGES_PAGE_SIZE`, `LimitConstants.ts`).
pub const SAVED_MESSAGES_PAGE_SIZE: u8 = 50;
/// Recent mentions per page (`MAX_MESSAGES_PER_CHANNEL`, as `RecentMentionCommands.ts` asks).
pub const MENTIONS_PAGE_SIZE: u8 = 50;
/// The API error code of a save over the bookmark limit.
const MAX_BOOKMARKS: &str = "MAX_BOOKMARKS";

/// The pinned messages of the channels whose popout was opened.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pins {
    /// The channel whose pins popout is open.
    pub open: Option<Snowflake>,
    pub by_channel: HashMap<Snowflake, PinsList>,
    /// The newest pin time acked per channel in this session.
    acked: HashMap<Snowflake, Timestamp>,
}

/// One channel's pins, newest first, as loaded so far.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PinsList {
    pub items: Vec<PinnedMessage>,
    pub has_more: bool,
    /// The page request on its way.
    pub loading: Option<EffectId>,
    /// The cursor of that request (`None`: the newest page, which replaces the list).
    loading_before: Option<Timestamp>,
}

/// The inbox popout.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Inbox {
    /// The tab shown, when the popout is open.
    pub open: Option<InboxTab>,
    /// Newest bookmark first.
    pub bookmarks: Vec<SavedMessage>,
    pub mentions: Vec<Message>,
    /// A request for the shown tab on its way.
    pub loading: Option<EffectId>,
    /// Whether each list was fetched in this session.
    pub bookmarks_loaded: bool,
    pub mentions_loaded: bool,
    /// The last page of each list was full: there may be more (`hasMore`, #395).
    pub bookmarks_more: bool,
    pub mentions_more: bool,
    /// The request on its way is a next page, to add to the list (`isLoadingMore`).
    pub loading_more: bool,
    /// Why the last bookmark was not added, until the inbox closes or a bookmark is removed.
    pub refusal: Option<InboxRefusal>,
    /// Save requests on their way, by message.
    saving: HashMap<EffectId, Snowflake>,
    loading_tab: Option<InboxTab>,
}

/// Why a bookmark was not added.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum InboxRefusal {
    /// "Bookmark limit reached": the user has `max` bookmarks.
    BookmarkLimit { max: u32 },
}

impl Pins {
    pub(crate) fn reduce(
        &mut self,
        event: &CoreEvent,
        ctx: &ChatCtx<'_>,
        effects: &mut Effects<'_>,
    ) {
        match event {
            CoreEvent::User(action) => match action {
                UserAction::OpenPins(channel_id) => self.open(*channel_id, ctx, effects),
                UserAction::ClosePins => self.open = None,
                UserAction::LoadMorePins => self.load_more(effects),
                _ => {}
            },
            CoreEvent::Api(result) => match result {
                ApiResult::Pins {
                    channel_id,
                    before,
                    page,
                } => {
                    let Some(list) = self.by_channel.get_mut(channel_id) else {
                        return;
                    };
                    if list.loading.is_none() || list.loading_before != *before {
                        tracing::debug!(%channel_id, "dropping a pins page nobody is waiting for");
                        return;
                    }
                    list.loading = None;
                    list.loading_before = None;
                    if before.is_none() {
                        list.items.clear();
                    }
                    list.items.extend(page.items.iter().cloned());
                    list.has_more = page.has_more;
                }
                ApiResult::Pinned {
                    channel_id,
                    message_id,
                    pinned,
                } => {
                    if *pinned {
                        self.changed(*channel_id, effects);
                    } else {
                        self.remove(*channel_id, &[*message_id]);
                    }
                }
                ApiResult::PinsAcked { .. } => {}
                _ => {}
            },
            CoreEvent::Gateway(event) => match event {
                GatewayEvent::ChannelPinsUpdate { channel_id, .. } => {
                    self.changed(*channel_id, effects);
                }
                GatewayEvent::MessageDelete { id, channel_id, .. } => {
                    self.remove(*channel_id, &[*id]);
                }
                GatewayEvent::MessageDeleteBulk {
                    ids, channel_id, ..
                } => self.remove(*channel_id, ids),
                GatewayEvent::MessageUpdate(update) => {
                    // Unpinned elsewhere.
                    if update.pinned == Some(false) {
                        self.remove(update.channel_id, &[update.id]);
                    }
                }
                GatewayEvent::ChannelDelete(channel) => {
                    self.by_channel.remove(&channel.id);
                    if self.open == Some(channel.id) {
                        self.open = None;
                    }
                }
                _ => {}
            },
            CoreEvent::EffectFailed { id, .. } => {
                // A first page that failed is asked for again on the next opening.
                self.by_channel.retain(|_, list| {
                    list.loading != Some(*id)
                        || !list.items.is_empty()
                        || list.loading_before.is_some()
                });
                for list in self.by_channel.values_mut() {
                    if list.loading == Some(*id) {
                        list.loading = None;
                        list.loading_before = None;
                    }
                }
            }
            _ => {}
        }
    }

    fn open(&mut self, channel_id: Snowflake, ctx: &ChatCtx<'_>, effects: &mut Effects<'_>) {
        let Some(channel) = ctx.channels.by_id.get(&channel_id) else {
            return;
        };
        self.open = Some(channel_id);
        if !self.by_channel.contains_key(&channel_id) {
            self.fetch(channel_id, None, effects);
        }
        // `ReadStates.ackPins`: only when there are pins newer than the ones read.
        if let Some(last_pin) = channel.last_pin_timestamp {
            let read = ctx
                .read_state
                .by_channel
                .get(&channel_id)
                .and_then(|state| state.last_pin_timestamp);
            let acked = self.acked.get(&channel_id).copied();
            if read.max(acked) < Some(last_pin) {
                self.acked.insert(channel_id, last_pin);
                effects.api(ApiRequest::AckPins { channel_id });
            }
        }
    }

    fn load_more(&mut self, effects: &mut Effects<'_>) {
        let Some(channel_id) = self.open else {
            return;
        };
        let Some(list) = self.by_channel.get(&channel_id) else {
            return;
        };
        if !list.has_more || list.loading.is_some() {
            return;
        }
        let Some(before) = list.items.last().map(|pin| pin.pinned_at) else {
            return;
        };
        self.fetch(channel_id, Some(before), effects);
    }

    fn fetch(
        &mut self,
        channel_id: Snowflake,
        before: Option<Timestamp>,
        effects: &mut Effects<'_>,
    ) {
        let id = effects.api(ApiRequest::FetchPins {
            channel_id,
            query: PinsQuery {
                limit: PINS_PAGE_SIZE,
                before,
            },
        });
        let list = self.by_channel.entry(channel_id).or_default();
        list.loading = Some(id);
        list.loading_before = before;
    }

    /// The channel's pins changed: the open popout reloads its newest page, a closed one
    /// forgets what it had.
    fn changed(&mut self, channel_id: Snowflake, effects: &mut Effects<'_>) {
        if self.open == Some(channel_id) {
            let reloading = self
                .by_channel
                .get(&channel_id)
                .is_some_and(|list| list.loading.is_some() && list.loading_before.is_none());
            if !reloading {
                self.fetch(channel_id, None, effects);
            }
        } else {
            self.by_channel.remove(&channel_id);
        }
    }

    fn remove(&mut self, channel_id: Snowflake, ids: &[Snowflake]) {
        if let Some(list) = self.by_channel.get_mut(&channel_id) {
            list.items.retain(|pin| !ids.contains(&pin.message.id));
        }
    }
}

impl Inbox {
    pub(crate) fn reduce(
        &mut self,
        event: &CoreEvent,
        ctx: &ChatCtx<'_>,
        effects: &mut Effects<'_>,
    ) {
        match event {
            CoreEvent::User(action) => match action {
                UserAction::OpenInbox(tab) => self.open(*tab, effects),
                UserAction::CloseInbox => {
                    self.open = None;
                    self.refusal = None;
                }
                UserAction::ToggleBookmark {
                    channel_id,
                    message_id,
                } => self.toggle(*channel_id, *message_id, ctx, effects),
                UserAction::LoadMoreInbox => self.load_more(effects),
                // "Remove mention": gone at once, the server told (`RecentMentionCommands.remove`).
                UserAction::RemoveRecentMention(message_id)
                    if self
                        .mentions
                        .iter()
                        .any(|message| message.id == *message_id) =>
                {
                    self.mentions.retain(|message| message.id != *message_id);
                    effects.api(ApiRequest::DeleteRecentMention {
                        message_id: *message_id,
                    });
                }
                _ => {}
            },
            CoreEvent::Api(result) => match result {
                ApiResult::SavedMessages { before, items } => {
                    if self.loading_tab != Some(InboxTab::Bookmarks) {
                        return;
                    }
                    self.loading = None;
                    self.loading_tab = None;
                    self.loading_more = false;
                    self.bookmarks_loaded = true;
                    self.bookmarks_more = items.len() >= usize::from(SAVED_MESSAGES_PAGE_SIZE);
                    if before.is_none() {
                        self.bookmarks.clone_from(items);
                    } else {
                        self.bookmarks.extend(items.iter().cloned());
                    }
                }
                ApiResult::RecentMentions(messages) => {
                    if self.loading_tab != Some(InboxTab::Mentions) {
                        return;
                    }
                    self.loading = None;
                    self.loading_tab = None;
                    self.mentions_loaded = true;
                    self.mentions_more = messages.len() >= usize::from(MENTIONS_PAGE_SIZE);
                    if std::mem::take(&mut self.loading_more) {
                        // A next page: after those known, without one twice.
                        for message in messages {
                            if !self.mentions.iter().any(|known| known.id == message.id) {
                                self.mentions.push(message.clone());
                            }
                        }
                    } else {
                        self.mentions.clone_from(messages);
                    }
                }
                ApiResult::Saved { message_id, saved } => {
                    if *saved {
                        self.saving.retain(|_, message| message != message_id);
                        // The gateway's `SAVED_MESSAGE_CREATE` usually came first.
                        if !self.is_saved(*message_id)
                            && let Some(message) = find_message(ctx, *message_id)
                        {
                            self.bookmarks
                                .insert(0, SavedMessage::from_message(message.clone()));
                        }
                    } else {
                        self.unsave(*message_id);
                    }
                }
                ApiResult::RecentMentionDeleted { message_id } => {
                    self.mentions.retain(|message| message.id != *message_id);
                }
                _ => {}
            },
            CoreEvent::Gateway(event) => match event {
                GatewayEvent::SavedMessageCreate(entry) => {
                    if !self.is_saved(entry.message_id) {
                        self.bookmarks.insert(0, (**entry).clone());
                    }
                }
                GatewayEvent::SavedMessageDelete { message_id } => self.unsave(*message_id),
                GatewayEvent::RecentMentionDelete { message_id } => {
                    self.mentions.retain(|message| message.id != *message_id);
                }
                _ => {}
            },
            CoreEvent::EffectFailed { id, error } => {
                if self.loading == Some(*id) {
                    self.loading = None;
                    self.loading_tab = None;
                    self.loading_more = false;
                }
                if self.saving.remove(id).is_some() && is_bookmark_limit(error) {
                    self.refusal = Some(InboxRefusal::BookmarkLimit {
                        max: limits(ctx).max_bookmarks,
                    });
                }
            }
            _ => {}
        }
    }

    /// Whether this message is among the bookmarks the client knows.
    #[must_use]
    pub fn is_saved(&self, message_id: Snowflake) -> bool {
        self.bookmarks
            .iter()
            .any(|entry| entry.message_id == message_id)
    }

    fn unsave(&mut self, message_id: Snowflake) {
        self.bookmarks
            .retain(|entry| entry.message_id != message_id);
    }

    fn open(&mut self, tab: InboxTab, effects: &mut Effects<'_>) {
        self.open = Some(tab);
        let loaded = match tab {
            InboxTab::Bookmarks => self.bookmarks_loaded,
            InboxTab::Mentions => self.mentions_loaded,
        };
        if loaded || self.loading_tab == Some(tab) {
            return;
        }
        let request = match tab {
            InboxTab::Bookmarks => ApiRequest::FetchSavedMessages {
                limit: SAVED_MESSAGES_PAGE_SIZE,
                before: None,
            },
            InboxTab::Mentions => ApiRequest::FetchRecentMentions(MentionsQuery {
                limit: MENTIONS_PAGE_SIZE,
                before: None,
                roles: None,
                everyone: None,
                guilds: None,
            }),
        };
        self.loading = Some(effects.api(request));
        self.loading_tab = Some(tab);
        self.loading_more = false;
    }

    /// The next page of the open tab, once its list is loaded, while the last page was full
    /// and nothing is on its way (`loadMore` at 80 % of the scroll, #395): bookmarks before
    /// the last one's message (`cursor`), mentions before the last mention.
    fn load_more(&mut self, effects: &mut Effects<'_>) {
        let Some(tab) = self.open else {
            return;
        };
        if self.loading.is_some() {
            return;
        }
        let request = match tab {
            InboxTab::Bookmarks if self.bookmarks_loaded && self.bookmarks_more => {
                let Some(last) = self.bookmarks.last() else {
                    return;
                };
                ApiRequest::FetchSavedMessages {
                    limit: SAVED_MESSAGES_PAGE_SIZE,
                    before: Some(last.message_id),
                }
            }
            InboxTab::Mentions if self.mentions_loaded && self.mentions_more => {
                let Some(last) = self.mentions.last() else {
                    return;
                };
                ApiRequest::FetchRecentMentions(MentionsQuery {
                    limit: MENTIONS_PAGE_SIZE,
                    before: Some(last.id),
                    roles: None,
                    everyone: None,
                    guilds: None,
                })
            }
            _ => return,
        };
        self.loading = Some(effects.api(request));
        self.loading_tab = Some(tab);
        self.loading_more = true;
    }

    /// "Bookmark" / "Remove bookmark" (`requestToggleBookmark`). At the limit a new bookmark
    /// is refused before asking; the server's `MAX_BOOKMARKS` is shown the same way.
    fn toggle(
        &mut self,
        channel_id: Snowflake,
        message_id: Snowflake,
        ctx: &ChatCtx<'_>,
        effects: &mut Effects<'_>,
    ) {
        if self.is_saved(message_id) {
            self.refusal = None;
            effects.api(ApiRequest::UnsaveMessage { message_id });
            return;
        }
        let max = limits(ctx).max_bookmarks;
        if self.bookmarks.len() >= usize::try_from(max).unwrap_or(usize::MAX) {
            self.refusal = Some(InboxRefusal::BookmarkLimit { max });
            return;
        }
        let id = effects.api(ApiRequest::SaveMessage {
            channel_id,
            message_id,
        });
        self.saving.insert(id, message_id);
    }
}

fn is_bookmark_limit(error: &CoreError) -> bool {
    matches!(error, CoreError::Http { code: Some(code), .. } if code == MAX_BOOKMARKS)
}

fn find_message<'a>(ctx: &'a ChatCtx<'_>, message_id: Snowflake) -> Option<&'a Message> {
    ctx.messages
        .by_channel
        .values()
        .find_map(|channel| channel.items.get(&message_id))
        .map(|record| &record.message)
}

/// The chat limits as the reducers see them: [`chat::limits`](super::limits) without the
/// whole store.
fn limits(ctx: &ChatCtx<'_>) -> ChatLimits {
    super::state::resolve_limits(
        ctx.session,
        ctx.guilds,
        ctx.channels,
        ctx.ui.selected_channel,
    )
}
