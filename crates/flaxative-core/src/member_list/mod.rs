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
//! # Ranges that follow the viewport (#195)
//!
//! The ranges follow the list's scroll position, as the web app's do (`ChannelMembers.tsx`
//! `commitRangeUpdate`, `useMemberListSubscription.ts`). The UI reports the rows its viewport
//! shows ([`UserAction::MemberListViewport`]), and [`ranges::window`] turns them into the
//! resident range `[0, 99]` and the 100-row pages of the viewport and a buffer either side,
//! at most ten ranges ([`MemberLists::desired`]):
//!
//! - a list is subscribed with `[[0, 99]]` at once, so opening a channel costs one request
//!   and a list of up to 100 rows never sends a second;
//! - other ranges wait [`SETTLE_AFTER`] (50 ms; a newer viewport replaces them, one back to
//!   the desired ranges drops them), then become the desired ones: the rows outside them are
//!   dropped at once and they are sent;
//! - an update that changes the length of the list computes the ranges of the last viewport
//!   again, without the UI;
//! - of what an update brings, only the rows inside the desired ranges are kept: after
//!   merging two requests the server keeps sending the rows of their union
//!   (`guild_subscription_handler.erl`), and an answer may come after the ranges moved on;
//! - the viewport and the ranges are forgotten when another list is shown or the member list
//!   is closed; a change waiting to settle is forgotten when the session goes down, and a
//!   reconnect (and the resume refresh above) sends the desired ranges again.
//!
//! # Ranges that do not arrive
//!
//! A list is *hydrated* ([`MemberList::hydrated`], `MemberListHydration.ts`) when the server
//! has sent it and every row of the desired ranges inside it is a header row or a row the
//! client holds. Each send of the desired ranges arms a timer of [`STALL_AFTER`] (1 s); when it
//! fires and the list is not hydrated, a **recovery** (at most [`MAX_RECOVERIES`] in a row):
//! the desired ranges are sent without the missing ones ([`MemberList::missing`]; none left
//! unsubscribes the list), then, [`REFRESH_AFTER`] later, whole again, so that the server sees
//! the missing ranges as new and syncs them. The web app sends the same request again instead
//! (`useMemberListSubscription.ts` `resendStaleSubscription`), which the server answers with
//! nothing for ranges the session already holds (`compute_ranges_to_sync`, as after a resume
//! above), and the two requests are a second apart for the same reason as the resume refresh.
//! An update that completes the desired ranges resets the count; a viewport that keeps them
//! arms the timer again if they are not hydrated (`verifyHydration`). A recovery in flight is
//! abandoned when the ranges change, another list is shown or the session goes down.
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

pub mod layout;
pub mod ranges;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;
use std::time::Duration;

use fluxer_proto::gateway::{
    GuildMemberListUpdate, GuildSubscription, LazyRequest, MemberListGroup, MemberListGroupId,
    MemberListItem, MemberListOp, MemberListPresence, MemberListRange,
};
use fluxer_proto::models::{Activity, CustomStatus};
use fluxer_proto::{ChannelType, GatewayEvent, GuildMember, Presence, Snowflake, UserStatus};

use crate::channels::Channels;
use crate::effect::{Effect, Effects};
use crate::event::{CoreEvent, GatewayState, UserAction};
use crate::guilds::Guilds;
use crate::ids::TimerId;
use crate::ui::UiState;
use layout::{Layout, RowKind};

/// How long after a resume the member list is subscribed again, once its unsubscription
/// has reached the server (see the [module documentation](self)).
pub const REFRESH_AFTER: Duration = Duration::from_secs(1);

/// How long new ranges wait before they are asked for, so that a scroll sends one request
/// (`MEMBER_LIST_SUBSCRIPTION_SETTLE_MS`).
pub const SETTLE_AFTER: Duration = Duration::from_millis(50);

/// How long after a send the desired ranges should be hydrated; past it, a recovery
/// (`MEMBER_LIST_RESUBSCRIBE_DELAY_MS`).
pub const STALL_AFTER: Duration = Duration::from_secs(1);

/// The most recoveries in a row before the client waits for the ranges to change or the session
/// to come back (`MAX_RESUBSCRIBE_ATTEMPTS`).
pub const MAX_RECOVERIES: u8 = 3;

/// The ranges of a list without a viewport: the first page only.
const RESIDENT_ONLY: &[MemberListRange] = &[ranges::RESIDENT];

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
    /// Where each row is, from `groups` and `member_count`; rebuilt in `apply`.
    layout: Layout,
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
            layout: Layout::default(),
        }
    }

    /// How many rows the whole list has: each group's header and members, or the member
    /// count for a list without groups; at most [`layout::MAX_ROWS`].
    #[must_use]
    pub fn total_rows(&self) -> u64 {
        self.layout.total_rows()
    }

    /// Where each row of the list is. Built when an update is applied, never per frame.
    #[must_use]
    pub fn layout(&self) -> &Layout {
        &self.layout
    }

    /// The row `index`, if the client holds it.
    #[must_use]
    pub fn row(&self, index: u64) -> Option<&MemberListRow> {
        self.rows.get(&index)
    }

    /// The rows the client holds among `rows`, in order, with their index. Costs the rows it
    /// yields, never the whole list.
    pub fn rows_in(&self, rows: Range<u64>) -> impl Iterator<Item = (u64, &MemberListRow)> {
        // `BTreeMap::range` panics on a range whose start is past its end.
        let rows = rows.start..rows.end.max(rows.start);
        self.rows.range(rows).map(|(index, row)| (*index, row))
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
        match self.layout.kind(index) {
            RowKind::Header { group } | RowKind::Member { group, .. } => self.groups.get(group),
            RowKind::Past => None,
        }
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

    /// Every row of `ranges` inside the list is a header row or a row the client holds
    /// (`MemberListHydration.ts`). Rows past the end of the list count as hydrated. A
    /// `MemberList` exists only once the server has sent a payload for it, so a list the
    /// client does not have is not hydrated (the caller's `None`).
    #[must_use]
    pub fn hydrated(&self, ranges: &[MemberListRange]) -> bool {
        ranges.iter().all(|range| self.range_hydrated(*range))
    }

    /// The ranges of `ranges` with a row that is neither a header row nor held, in order.
    #[must_use]
    pub fn missing(&self, ranges: &[MemberListRange]) -> Vec<MemberListRange> {
        ranges
            .iter()
            .copied()
            .filter(|range| !self.range_hydrated(*range))
            .collect()
    }

    /// Costs the rows of the range inside the list (at most [`layout::MAX_ROWS`]; 100 for a
    /// range of `desired`).
    fn range_hydrated(&self, MemberListRange(start, end): MemberListRange) -> bool {
        let total = self.total_rows();
        if start >= total || start > end {
            return true;
        }
        (start..=end.min(total - 1)).all(|row| {
            matches!(self.layout.kind(row), RowKind::Header { .. }) || self.rows.contains_key(&row)
        })
    }

    /// Drops the rows outside `desired` (`pruneListStateToRanges`).
    fn prune(&mut self, desired: &[MemberListRange]) {
        self.rows
            .retain(|index, _| ranges::contains(desired, *index));
    }

    /// `MemberSidebar.applyListUpdate`: each `SYNC` replaces the rows of its range with its
    /// items, in order; a group without members takes no row, an unreadable item an empty
    /// one. Only the rows inside `desired` are kept, whatever the server sent, and rows past
    /// the end of the list are dropped.
    fn apply(&mut self, update: &GuildMemberListUpdate, desired: &[MemberListRange]) {
        self.member_count = update.member_count;
        self.online_count = update.online_count;
        self.groups = update
            .groups
            .iter()
            .filter(|group| group.count > 0)
            .cloned()
            .collect();
        self.layout = Layout::of(&self.groups, self.member_count);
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
                // A row outside the desired ranges is not kept (finding 3 of the spec).
                let kept = ranges::contains(desired, index);
                match item {
                    MemberListItem::Group(group) if group.count == 0 => continue,
                    MemberListItem::Group(group) if kept => {
                        self.rows.insert(index, MemberListRow::Group(group.clone()));
                    }
                    MemberListItem::Member(member) if kept => {
                        self.rows.insert(
                            index,
                            MemberListRow::Member(Box::new(ListedMember {
                                member: member.member.clone(),
                                presence: member.presence.as_ref().map(RowPresence::from),
                            })),
                        );
                    }
                    MemberListItem::Group(_)
                    | MemberListItem::Member(_)
                    | MemberListItem::Unreadable => {}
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
    /// The member list shown, and the ranges wanted of it; `None` when none is shown.
    shown: Option<ShownList>,
}

/// The member list shown and its ranges (spec §6.2). Forgotten when another list is shown or
/// the member list is closed.
#[derive(Clone, Debug)]
struct ShownList {
    guild_id: Snowflake,
    channel_id: Snowflake,
    /// The last viewport the UI reported, kept to compute the ranges again when the length of
    /// the list changes.
    viewport: Option<Viewport>,
    /// The ranges wanted: `[[0, 99]]` until a viewport says otherwise. Always built by
    /// [`ranges::window`].
    desired: Vec<MemberListRange>,
    /// Ranges waiting [`SETTLE_AFTER`] to become `desired`, with the timer they wait for.
    pending: Option<(Vec<MemberListRange>, TimerId)>,
    /// The [`STALL_AFTER`] timer after which `desired` should be hydrated.
    stall: Option<TimerId>,
    /// The recoveries made in a row, at most [`MAX_RECOVERIES`].
    recoveries: u8,
    /// A recovery's timer between its two requests: until it fires, `desired` is not sent.
    regain: Option<TimerId>,
}

/// A [`UserAction::MemberListViewport`], as given (`ranges::window` clamps it).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Viewport {
    first: u64,
    last: u64,
    buffer: u16,
}

impl ShownList {
    fn new(guild_id: Snowflake, channel_id: Snowflake) -> Self {
        Self {
            guild_id,
            channel_id,
            viewport: None,
            desired: RESIDENT_ONLY.to_vec(),
            pending: None,
            stall: None,
            recoveries: 0,
            regain: None,
        }
    }

    /// Forgets the stall timer, the recovery count and a recovery in flight.
    fn settle_recovery(&mut self) {
        self.stall = None;
        self.recoveries = 0;
        self.regain = None;
    }

    fn is(&self, guild_id: Snowflake, channel_id: Snowflake) -> bool {
        self.guild_id == guild_id && self.channel_id == channel_id
    }

    /// The ranges of the last viewport in a list of `total` rows: dropped when they are the
    /// desired ones, otherwise made to wait [`SETTLE_AFTER`] (a pending change for other
    /// ranges is replaced and its timer forgotten; one for the same ranges keeps its timer).
    /// Returns whether they are the desired ones.
    fn retarget(&mut self, total: Option<u64>, effects: &mut Effects<'_>) -> bool {
        let Some(Viewport {
            first,
            last,
            buffer,
        }) = self.viewport
        else {
            return false;
        };
        let wanted = ranges::window(first, last, buffer, total);
        if wanted == self.desired {
            self.pending = None;
            return true;
        }
        if self
            .pending
            .as_ref()
            .is_some_and(|(pending, _)| *pending == wanted)
        {
            return false;
        }
        self.pending = Some((wanted, effects.schedule(SETTLE_AFTER)));
        false
    }
}

impl MemberLists {
    /// The ranges wanted for the member list shown in `guild` (`[[0, 99]]` without one, or
    /// before its viewport says otherwise).
    #[must_use]
    pub fn desired(&self, guild: Snowflake) -> &[MemberListRange] {
        self.subscription
            .shown
            .as_ref()
            .filter(|shown| shown.guild_id == guild)
            .map_or(RESIDENT_ONLY, |shown| shown.desired.as_slice())
    }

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
        let desired = self
            .subscription
            .shown
            .as_ref()
            .filter(|shown| shown.is(update.guild_id, channel))
            .map_or(RESIDENT_ONLY, |shown| shown.desired.as_slice());
        let list = self
            .by_guild
            .entry(update.guild_id)
            .or_insert_with(|| MemberList::new(channel));
        if list.channel_id != channel {
            *list = MemberList::new(channel);
        }
        list.apply(update, desired);
    }

    /// The list of `channel_id` in `guild_id`, if the client has it.
    fn list_of(&self, guild_id: Snowflake, channel_id: Snowflake) -> Option<&MemberList> {
        self.by_guild
            .get(&guild_id)
            .filter(|list| list.channel_id == channel_id)
    }

    /// How many rows the list of `channel_id` in `guild_id` has, if the client has it.
    fn total_rows(&self, guild_id: Snowflake, channel_id: Snowflake) -> Option<u64> {
        self.list_of(guild_id, channel_id)
            .map(MemberList::total_rows)
    }

    /// The ranges of `ranges` the list of `channel_id` does not have: all of them before the
    /// server sent it.
    fn missing(
        &self,
        guild_id: Snowflake,
        channel_id: Snowflake,
        ranges: &[MemberListRange],
    ) -> Vec<MemberListRange> {
        self.list_of(guild_id, channel_id)
            .map_or_else(|| ranges.to_vec(), |list| list.missing(ranges))
    }

    /// Follows the list shown: forgets the ranges of the one shown before (its rows are cut to
    /// the first page), takes the viewport the UI reports, computes the ranges again when an
    /// update changes the list's length, and commits the ranges whose settle timer fired.
    fn follow_viewport(
        &mut self,
        event: &CoreEvent,
        shown: Option<(Snowflake, Snowflake)>,
        effects: &mut Effects<'_>,
    ) {
        let current = self
            .subscription
            .shown
            .as_ref()
            .map(|list| (list.guild_id, list.channel_id));
        if current != shown {
            if let Some((guild_id, _)) = current
                && let Some(list) = self.by_guild.get_mut(&guild_id)
            {
                list.prune(RESIDENT_ONLY);
            }
            self.subscription.shown =
                shown.map(|(guild_id, channel_id)| ShownList::new(guild_id, channel_id));
        }
        let Some((guild_id, channel_id)) = shown else {
            return;
        };
        let total = self.total_rows(guild_id, channel_id);
        let hydrated = self.subscription.shown.as_ref().is_some_and(|list| {
            self.list_of(guild_id, channel_id)
                .is_some_and(|held| held.hydrated(&list.desired))
        });
        let Subscription {
            live,
            sent,
            refresh,
            shown,
            ..
        } = &mut self.subscription;
        let Some(list) = shown.as_mut() else {
            return;
        };
        match event {
            CoreEvent::User(UserAction::MemberListViewport {
                guild_id: for_guild,
                channel_id: for_channel,
                first,
                last,
                buffer,
            }) if list.is(*for_guild, *for_channel) => {
                list.viewport = Some(Viewport {
                    first: *first,
                    last: *last,
                    buffer: *buffer,
                });
                // The ranges stay: if they are out and not hydrated, the stall timer again
                // (`verifyHydration`).
                let requested = sent.as_ref().is_some_and(|(guild, channel, ranges)| {
                    list.is(*guild, *channel) && *ranges == list.desired
                });
                if list.retarget(total, effects)
                    && !hydrated
                    && requested
                    && *live
                    && refresh.is_none()
                    && list.stall.is_none()
                    && list.regain.is_none()
                    && list.recoveries < MAX_RECOVERIES
                {
                    list.stall = Some(effects.schedule(STALL_AFTER));
                }
            }
            CoreEvent::Gateway(GatewayEvent::GuildMemberListUpdate(update))
                if update
                    .channel()
                    .is_some_and(|channel| list.is(update.guild_id, channel)) =>
            {
                if hydrated {
                    list.stall = None;
                    list.recoveries = 0;
                }
                list.retarget(total, effects);
            }
            CoreEvent::Timer(id) if list.pending.as_ref().is_some_and(|(_, timer)| timer == id) => {
                if let Some((ranges, _)) = list.pending.take() {
                    list.desired = ranges;
                }
                list.settle_recovery();
                if let Some(held) = self
                    .by_guild
                    .get_mut(&guild_id)
                    .filter(|held| held.channel_id == channel_id)
                {
                    held.prune(&list.desired);
                }
            }
            _ => {}
        }
    }

    /// The timers of a recovery (see the [module documentation](self#ranges-that-do-not-arrive)):
    /// the stall timer finds `desired` hydrated (the count goes back to 0) or not (the first
    /// request of a recovery, if fewer than [`MAX_RECOVERIES`] were made); the second timer
    /// lets the send path send `desired` again.
    fn recover(&mut self, event: &CoreEvent, effects: &mut Effects<'_>) {
        let CoreEvent::Timer(id) = event else {
            return;
        };
        let Some(list) = self.subscription.shown.as_mut() else {
            return;
        };
        if list.regain == Some(*id) {
            list.regain = None;
            return;
        }
        if list.stall != Some(*id) {
            return;
        }
        list.stall = None;
        let (guild_id, channel_id) = (list.guild_id, list.channel_id);
        let desired = list.desired.clone();
        let missing = self.missing(guild_id, channel_id, &desired);
        let subscription = &mut self.subscription;
        let Some(list) = subscription.shown.as_mut() else {
            return;
        };
        if missing.is_empty() {
            list.recoveries = 0;
            return;
        }
        if list.recoveries >= MAX_RECOVERIES || !subscription.live {
            return;
        }
        list.recoveries += 1;
        let rest = ranges::without(&desired, &missing);
        tracing::debug!(
            guild = %guild_id,
            channel = %channel_id,
            missing = missing.len(),
            attempt = list.recoveries,
            "member list ranges did not arrive; asking for them again"
        );
        let request = GuildSubscription {
            active: Some(true),
            member_list_channels: Some(BTreeMap::from([(channel_id, rest.clone())])),
            ..GuildSubscription::default()
        };
        effects.push(Effect::SendGateway(
            LazyRequest::guild(guild_id, request).into_envelope(),
        ));
        subscription.sent = Some((guild_id, channel_id, rest));
        list.regain = Some(effects.schedule(REFRESH_AFTER));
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
                if let Some(shown) = subscription.shown.as_mut() {
                    shown.settle_recovery();
                }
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
                if let Some(shown) = subscription.shown.as_mut() {
                    shown.pending = None;
                    shown.settle_recovery();
                }
            }
            _ => {}
        }
        let selected_guild = ui.selected_guild.filter(|id| {
            logged_in
                && guilds
                    .by_id
                    .get(id)
                    .is_some_and(|record| !record.unavailable)
        });
        let shown_channel = selected_guild.and_then(|guild_id| {
            ui.selected_channel
                .filter(|_| ui.member_list_open)
                .and_then(|id| channels.by_id.get(&id))
                .filter(|channel| {
                    channel.guild_id == Some(guild_id)
                        && channel.r#type != ChannelType::GuildCategory
                })
                .map(|channel| channel.id)
        });
        self.follow_viewport(event, selected_guild.zip(shown_channel), effects);
        self.recover(event, effects);
        let subscription = &mut self.subscription;
        if !logged_in || !subscription.live {
            return;
        }
        let Some(guild_id) = selected_guild else {
            return;
        };

        let mut request = GuildSubscription::default();
        if subscription.synced.insert(guild_id) {
            request.active = Some(true);
            request.sync = Some(true);
        }
        // Nothing is subscribed between the two requests of the resume refresh or of a
        // recovery: the second one is the send below, once their timer has fired.
        let recovering = subscription
            .shown
            .as_ref()
            .is_some_and(|shown| shown.regain.is_some());
        if let Some(channel_id) =
            shown_channel.filter(|_| subscription.refresh.is_none() && !recovering)
        {
            let shown = subscription
                .shown
                .as_mut()
                .filter(|shown| shown.is(guild_id, channel_id));
            let ranges = shown
                .as_ref()
                .map_or_else(|| RESIDENT_ONLY.to_vec(), |shown| shown.desired.clone());
            let wanted = (guild_id, channel_id, ranges);
            if subscription.sent.as_ref() != Some(&wanted) {
                request.active = Some(true);
                request.member_list_channels =
                    Some(BTreeMap::from([(channel_id, wanted.2.clone())]));
                subscription.channel_by_guild.insert(guild_id, channel_id);
                subscription.sent = Some(wanted);
                if let Some(shown) = shown {
                    shown.stall = Some(effects.schedule(STALL_AFTER));
                }
            }
        }
        if request != GuildSubscription::default() {
            effects.push(Effect::SendGateway(
                LazyRequest::guild(guild_id, request).into_envelope(),
            ));
        }
    }
}
