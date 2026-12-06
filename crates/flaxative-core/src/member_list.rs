//! [`MemberLists`]: the member list of each guild as the server sends it, and the op 14
//! subscription that makes it send one.
//!
//! The server puts only the user's own member (and the members in voice) into `READY` and
//! `GUILD_CREATE`; everyone else, with their presence, arrives in `GUILD_MEMBER_LIST_UPDATE`
//! for the channel the client subscribed to. This module does what the fork's web app does
//! (`GatewayGuildSubscriptionSynchronizer.ts`, `MemberSidebar.ts`,
//! `useMemberListSubscription.ts`):
//!
//! - when a guild is selected, `{active: true, sync: true}` for it, once per gateway session;
//! - while a channel of the selected guild is open and the member list is shown, its member
//!   list: `member_list_channels: {channel: [[0, 99]]}`;
//! - both again after every reconnect (a new session or a resume), as the web app does once
//!   the connection is ready again;
//! - after a resume, the list first dropped and subscribed again [`REFRESH_AFTER`] later
//!   (#706). The server does not replay `GUILD_MEMBER_LIST_UPDATE` on a resume
//!   (`session_dispatch.erl` `should_skip_replay_buffer`), and it answers a subscription to
//!   the ranges the session already holds with nothing (`guild_member_list_subscribe.erl`
//!   `compute_ranges_to_sync`), so without this whoever came online or went offline while
//!   the connection was down would stay as the list last showed them. The web app has the
//!   same gap. The second request waits because the server runs each op 14 in a worker of
//!   its own (`gateway_handler_dispatch.erl` `start_request_worker`): sent together, the
//!   subscription could reach the guild before the unsubscription and be undone by it.
//!
//! The web app widens the ranges as the list is scrolled. This client has no windowed list
//! yet, so once the answer says how long the list is, it subscribes enough ranges for all of
//! it, up to the server's limit of [`MEMBER_LIST_MAX_RANGES`] (1,000 rows). Longer lists show
//! their first 1,000 rows.
//!
//! # A row's presence (#1537)
//!
//! Each member row keeps the presence its own list entry carried ([`RowPresence`]: status,
//! custom status, first activity), and the row is drawn from that, never from the
//! account-wide [`PresenceState`](crate::presence::PresenceState), as the web app does
//! (`MemberSidebar.ts` keeps `presences`, `mobileUserIds` and `customStatuses` per list;
//! `useMemberListPresence.ts` reads them before the global store). The account-wide store has
//! one entry per user written by several sources (friends, group DMs, every guild's list),
//! so reading it let a friend's "online" put a green dot inside this community's "Offline"
//! section (#1537). In practice a row's presence changes with the next `SYNC` that covers
//! the row (the server re-sends it, in the section it now belongs to; it sends one for every
//! presence change of a listed member, `guild_member_list_write:queue_member_list_updates`).
//!
//! A `PRESENCE_UPDATE` carrying this guild's id is applied to the row too, but only while it
//! keeps the row on the same side of online/offline (one that would cross waits for the
//! `SYNC`). The server sends those only to sessions that named the user in op 14's `members`,
//! which this client never sends, so this path practically never runs; it is kept so that
//! such an update can never put a row at odds with its section. The web app applies no
//! `PRESENCE_UPDATE` to its rows.
//!
//! The user's own row shows the own presence instead, at once
//! ([`selectors::members::member_list`](crate::selectors::members::member_list)).
//!
//! Presences from friends, group DMs and other guilds never touch it.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::Duration;

use fluxer_proto::gateway::{
    GuildMemberListUpdate, GuildSubscription, LazyRequest, MEMBER_LIST_MAX_RANGES,
    MEMBER_LIST_RANGE_ROWS, MemberListGroup, MemberListGroupId, MemberListItem, MemberListOp,
    MemberListPresence, MemberListRange,
};
use fluxer_proto::models::{Activity, CustomStatus};
use fluxer_proto::{ChannelType, GatewayEvent, GuildMember, Presence, Snowflake, UserStatus};

use crate::channels::Channels;
use crate::effect::{Effect, Effects};
use crate::event::{CoreEvent, GatewayState};
use crate::guilds::Guilds;
use crate::ids::TimerId;
use crate::ui::UiState;

/// How long after a resume the member list is subscribed again, once its unsubscription
/// has reached the server (see the [module documentation](self)).
pub const REFRESH_AFTER: Duration = Duration::from_secs(1);

/// The server's member lists, one per guild (the one of the channel subscribed last in it),
/// and what this client asked the server for.
#[derive(Clone, Debug, Default)]
pub struct MemberLists {
    pub by_guild: HashMap<Snowflake, MemberList>,
    subscription: Subscription,
}

/// One channel's member list as the server laid it out.
#[derive(Clone, Debug, PartialEq)]
pub struct MemberList {
    /// The channel it lists the members of.
    pub channel_id: Snowflake,
    /// Members who can view the channel.
    pub member_count: u64,
    /// Of those, the ones online.
    pub online_count: u64,
    /// The groups with members, in list order: hoisted roles, `online`, `offline`.
    pub groups: Vec<MemberListGroup>,
    /// The rows received so far, by index; a group header takes a row too.
    pub rows: BTreeMap<u64, MemberListRow>,
}

/// One row of a [`MemberList`].
#[derive(Clone, Debug, PartialEq)]
pub enum MemberListRow {
    Group(MemberListGroup),
    Member(Box<ListedMember>),
}

/// A member row: the member and the presence their list entry carried.
#[derive(Clone, Debug, PartialEq)]
pub struct ListedMember {
    pub member: GuildMember,
    /// `None` when the row carried none (or an unreadable one): the row then falls back to
    /// the account-wide store.
    pub presence: Option<RowPresence>,
}

/// What a member row shows of the presence its list entry carried (see the [module
/// documentation](self#a-rows-presence)). Only what the row draws is kept: the status, the
/// custom status and the first activity (the one the row and the Activity section show);
/// `mobile`, `afk` and the presence's user are not. An offline row keeps neither custom
/// status nor activity.
#[derive(Clone, Debug, PartialEq)]
pub struct RowPresence {
    pub status: UserStatus,
    pub custom_status: Option<CustomStatus>,
    pub activity: Option<Activity>,
}

impl RowPresence {
    fn new(status: &UserStatus, custom: Option<&CustomStatus>, activities: &[Activity]) -> Self {
        if is_offline(status) {
            return Self {
                status: status.clone(),
                custom_status: None,
                activity: None,
            };
        }
        Self {
            status: status.clone(),
            custom_status: custom.cloned(),
            activity: activities.first().cloned(),
        }
    }

    /// Whether the presence says offline (or invisible, which others see as offline).
    #[must_use]
    pub fn is_offline(&self) -> bool {
        is_offline(&self.status)
    }
}

impl From<&MemberListPresence> for RowPresence {
    fn from(presence: &MemberListPresence) -> Self {
        Self::new(
            &presence.status,
            presence.custom_status.as_ref(),
            &presence.activities,
        )
    }
}

impl From<&Presence> for RowPresence {
    fn from(presence: &Presence) -> Self {
        Self::new(
            &presence.status,
            presence.custom_status.as_ref(),
            &presence.activities,
        )
    }
}

/// Offline or invisible: the side of the list a status belongs on.
fn is_offline(status: &UserStatus) -> bool {
    matches!(status, UserStatus::Offline | UserStatus::Invisible)
}

/// One group of a [`MemberList`] with the members of it the client has.
#[derive(Clone, Debug, PartialEq)]
pub struct MemberListSection<'a> {
    pub group: &'a MemberListGroup,
    /// In the server's order. Fewer than `group.count` when the group runs past the rows the
    /// client subscribed to.
    pub members: Vec<&'a ListedMember>,
}

impl MemberList {
    fn new(channel_id: Snowflake) -> Self {
        Self {
            channel_id,
            member_count: 0,
            online_count: 0,
            groups: Vec::new(),
            rows: BTreeMap::new(),
        }
    }

    /// How many rows the whole list has: each group's header and members, or the member
    /// count for a list without groups.
    #[must_use]
    pub fn total_rows(&self) -> u64 {
        if self.groups.is_empty() {
            return self.member_count;
        }
        self.groups
            .iter()
            .map(|group| group.count.saturating_add(1))
            .fold(0, u64::saturating_add)
    }

    /// The groups in order, each with the members received for its rows.
    #[must_use]
    pub fn sections(&self) -> Vec<MemberListSection<'_>> {
        let mut header = 0u64;
        self.groups
            .iter()
            .map(|group| {
                let first = header.saturating_add(1);
                let last = header.saturating_add(group.count);
                header = last.saturating_add(1);
                let members = self
                    .rows
                    .range(first..=last)
                    .filter_map(|(_, row)| match row {
                        MemberListRow::Member(member) => Some(&**member),
                        MemberListRow::Group(_) => None,
                    })
                    .collect();
                MemberListSection { group, members }
            })
            .collect()
    }

    /// The group whose rows include `index` (a header row counts as its group's).
    fn group_of(&self, index: u64) -> Option<&MemberListGroup> {
        let mut header = 0u64;
        self.groups.iter().find(|group| {
            let last = header.saturating_add(group.count);
            let found = index <= last;
            header = last.saturating_add(1);
            found
        })
    }

    /// A `PRESENCE_UPDATE` of this list's guild: the rows of its user take it, unless it
    /// would put a row on the other side of online/offline than its section (the `SYNC` the
    /// server sends for that change moves the row).
    fn apply_presence(&mut self, presence: &Presence) {
        let user_id = presence.user.id();
        let offline = is_offline(&presence.status);
        let indexes: Vec<u64> = self
            .rows
            .iter()
            .filter_map(|(index, row)| match row {
                MemberListRow::Member(listed) if listed.member.user.id() == user_id => Some(*index),
                _ => None,
            })
            .collect();
        for index in indexes {
            let section_offline = self
                .group_of(index)
                .map(|group| group.kind() == MemberListGroupId::Offline);
            if section_offline != Some(offline) {
                continue;
            }
            if let Some(MemberListRow::Member(listed)) = self.rows.get_mut(&index) {
                listed.presence = Some(RowPresence::from(presence));
            }
        }
    }

    /// `MemberSidebar.applyListUpdate` without the scroll window: each `SYNC` replaces the
    /// rows of its range with its items, in order; a group without members takes no row, an
    /// unreadable item an empty one. Rows past the end of the list are dropped.
    fn apply(&mut self, update: &GuildMemberListUpdate) {
        self.member_count = update.member_count;
        self.online_count = update.online_count;
        self.groups = update
            .groups
            .iter()
            .filter(|group| group.count > 0)
            .cloned()
            .collect();
        for op in &update.ops {
            let MemberListOp::Sync { range, items } = op else {
                continue;
            };
            if !range.is_valid() {
                continue;
            }
            let MemberListRange(start, end) = *range;
            let kept = self.rows.split_off(&start);
            self.rows
                .extend(kept.into_iter().filter(|(index, _)| *index > end));
            let mut index = start;
            for item in items {
                if index > end {
                    break;
                }
                match item {
                    MemberListItem::Group(group) if group.count == 0 => continue,
                    MemberListItem::Group(group) => {
                        self.rows.insert(index, MemberListRow::Group(group.clone()));
                    }
                    MemberListItem::Member(member) => {
                        self.rows.insert(
                            index,
                            MemberListRow::Member(Box::new(ListedMember {
                                member: member.member.clone(),
                                presence: member.presence.as_ref().map(RowPresence::from),
                            })),
                        );
                    }
                    MemberListItem::Unreadable => {}
                }
                index += 1;
            }
        }
        let total = self.total_rows();
        self.rows.split_off(&total);
    }
}

/// What the server has been asked for in the current gateway session.
#[derive(Clone, Debug, Default)]
struct Subscription {
    /// A gateway session is up (`READY` or `RESUMED` and no disconnect since).
    live: bool,
    /// Guilds sent `{active: true, sync: true}` in this session.
    synced: HashSet<Snowflake>,
    /// The member list subscribed last in this session: guild, channel, ranges.
    sent: Option<(Snowflake, Snowflake, Vec<MemberListRange>)>,
    /// The channel whose list each guild's updates are for: the one subscribed last there.
    channel_by_guild: HashMap<Snowflake, Snowflake>,
    /// The member list the session held when the connection dropped: guild and channel.
    held: Option<(Snowflake, Snowflake)>,
    /// After a resume, until this timer: no member list is subscribed (it was just dropped
    /// so that the next subscription is answered afresh).
    refresh: Option<TimerId>,
}

impl MemberLists {
    /// The member list of `guild`, if the server has sent one with at least one group.
    #[must_use]
    pub fn get(&self, guild: Snowflake) -> Option<&MemberList> {
        self.by_guild
            .get(&guild)
            .filter(|list| !list.groups.is_empty())
    }

    /// Forgets everything, when the account logs out.
    pub(crate) fn clear(&mut self) {
        *self = Self::default();
    }

    /// Keeps the lists. Called only while an account is logged in.
    pub(crate) fn reduce(&mut self, event: &GatewayEvent) {
        match event {
            // A new session: the server forgot the subscriptions, and the lists are stale.
            GatewayEvent::Ready(_) => {
                self.by_guild.clear();
                self.subscription.channel_by_guild.clear();
            }
            GatewayEvent::GuildMemberListUpdate(update) => self.apply(update),
            GatewayEvent::PresenceUpdate(presence) => {
                if let Some(list) = presence
                    .guild_id
                    .and_then(|guild| self.by_guild.get_mut(&guild))
                {
                    list.apply_presence(presence);
                }
            }
            GatewayEvent::GuildDelete {
                id,
                unavailable: false,
            } => {
                self.by_guild.remove(id);
                self.subscription.channel_by_guild.remove(id);
            }
            _ => {}
        }
    }

    fn apply(&mut self, update: &GuildMemberListUpdate) {
        let channel = update.channel();
        let wanted = self.subscription.channel_by_guild.get(&update.guild_id);
        let (Some(channel), Some(wanted)) = (channel, wanted) else {
            tracing::debug!(guild = %update.guild_id, "ignoring a member list not asked for");
            return;
        };
        if channel != *wanted {
            // A late update of the list subscribed before this one.
            tracing::debug!(guild = %update.guild_id, %channel, "ignoring a superseded member list");
            return;
        }
        if update.ops.iter().all(|op| match op {
            MemberListOp::Sync { range, .. } => !range.is_valid(),
            MemberListOp::Unknown => true,
        }) && !update.ops.is_empty()
        {
            tracing::debug!(guild = %update.guild_id, "ignoring a member list update without a usable op");
            return;
        }
        let list = self
            .by_guild
            .entry(update.guild_id)
            .or_insert_with(|| MemberList::new(channel));
        if list.channel_id != channel {
            *list = MemberList::new(channel);
        }
        list.apply(update);
    }

    /// Sends op 14 when what the client shows needs a subscription the current gateway
    /// session does not have yet. Runs after every reducer, with the selection as this event
    /// left it.
    pub(crate) fn subscribe(
        &mut self,
        event: &CoreEvent,
        logged_in: bool,
        ui: &UiState,
        guilds: &Guilds,
        channels: &Channels,
        effects: &mut Effects<'_>,
    ) {
        let subscription = &mut self.subscription;
        match event {
            // A new session holds nothing: everything is asked for afresh.
            CoreEvent::Gateway(GatewayEvent::Ready(_)) => {
                subscription.live = true;
                subscription.synced.clear();
                subscription.sent = None;
                subscription.held = None;
                subscription.refresh = None;
            }
            // A resumed session still holds its member list, but the updates sent while the
            // connection was down are lost: the list is dropped, and subscribed again once
            // the timer says the server has taken that in.
            CoreEvent::Gateway(GatewayEvent::Resumed) => {
                subscription.live = true;
                subscription.synced.clear();
                subscription.sent = None;
                if let Some((guild_id, channel_id)) = subscription.held.take() {
                    let request = GuildSubscription {
                        member_list_channels: Some(BTreeMap::from([(channel_id, Vec::new())])),
                        ..GuildSubscription::default()
                    };
                    effects.push(Effect::SendGateway(
                        LazyRequest::guild(guild_id, request).into_envelope(),
                    ));
                    subscription.refresh = Some(effects.schedule(REFRESH_AFTER));
                }
            }
            CoreEvent::Timer(id) if subscription.refresh == Some(*id) => {
                subscription.refresh = None;
            }
            // Any state but `Ready` means the session is down or being re-established; what
            // was asked for is asked for again once it is back.
            CoreEvent::GatewayState(state) if !matches!(state, GatewayState::Ready { .. }) => {
                subscription.live = false;
                subscription.synced.clear();
                if let Some((guild_id, channel_id, _)) = subscription.sent.take() {
                    subscription.held = Some((guild_id, channel_id));
                }
                subscription.refresh = None;
            }
            _ => {}
        }
        if !logged_in || !subscription.live {
            return;
        }
        let Some(guild_id) = ui.selected_guild.filter(|id| {
            guilds
                .by_id
                .get(id)
                .is_some_and(|record| !record.unavailable)
        }) else {
            return;
        };

        let mut request = GuildSubscription::default();
        if subscription.synced.insert(guild_id) {
            request.active = Some(true);
            request.sync = Some(true);
        }
        let shown_channel = ui
            .selected_channel
            .filter(|_| ui.member_list_open)
            .and_then(|id| channels.by_id.get(&id))
            .filter(|channel| {
                channel.guild_id == Some(guild_id) && channel.r#type != ChannelType::GuildCategory
            })
            .map(|channel| channel.id);
        if let Some(channel_id) = shown_channel.filter(|_| subscription.refresh.is_none()) {
            let ranges = wanted_ranges(
                self.by_guild
                    .get(&guild_id)
                    .filter(|list| list.channel_id == channel_id),
            );
            let wanted = (guild_id, channel_id, ranges);
            if subscription.sent.as_ref() != Some(&wanted) {
                request.active = Some(true);
                request.member_list_channels =
                    Some(BTreeMap::from([(channel_id, wanted.2.clone())]));
                subscription.channel_by_guild.insert(guild_id, channel_id);
                subscription.sent = Some(wanted);
            }
        }
        if request != GuildSubscription::default() {
            effects.push(Effect::SendGateway(
                LazyRequest::guild(guild_id, request).into_envelope(),
            ));
        }
    }
}

/// Enough ranges for the whole of `list` (the first one before it is known), at most
/// [`MEMBER_LIST_MAX_RANGES`].
fn wanted_ranges(list: Option<&MemberList>) -> Vec<MemberListRange> {
    let rows = list.map_or(0, MemberList::total_rows);
    let windows = rows
        .div_ceil(MEMBER_LIST_RANGE_ROWS)
        .clamp(1, MEMBER_LIST_MAX_RANGES as u64);
    (0..windows).map(MemberListRange::window).collect()
}
