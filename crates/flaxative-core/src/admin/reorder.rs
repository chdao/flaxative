//! Dragging channels and categories in the sidebar (spec §3.8, §6.2 "Reorder").
//!
//! A drop ([`ChannelMove`]) becomes the original's one-element positions request
//! ([`operation`], `app/…/layout/utils/ChannelMoveOperation.ts` `createChannelMoveOperation`,
//! over the drop results of `…/layout/dnd/ChannelReorderStateMachine.ts`). The sidebar shows
//! the new order at once ([`PendingMove`], applied by [`pending_layout`] in
//! [`channel_tree`](crate::selectors::channel_tree)) until `CHANNEL_UPDATE_BULK` names the
//! moved channel, the request fails for good, or 10 s pass without either. A transient
//! failure is retried up to 5 times (`GuildCommands.ts` `moveChannel`, `retries: 5`, with
//! `RestTransport.ts`' backoff without its jitter).
//!
//! Where a channel lands among the text and voice channels of a category is the original's:
//! a category lists its text-like channels (text, announcement, link, forum, media) before
//! its voice channels, so a voice channel dropped among text channels moves down to just
//! after the last of them, and a text channel dropped among (or after) voice channels moves
//! up to just before the first of them.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::time::Duration;

use flaxative_i18n::{msg, t};
use fluxer_proto::models::ChannelPosition;
use fluxer_proto::{Channel, ChannelType, Permissions, Snowflake};

use super::{Admin, AdminAction, AdminCtx};
use crate::app::App;
use crate::channels::Channels;
use crate::chat::Confirm;
use crate::effect::{ApiRequest, Effects};
use crate::error::CoreError;
use crate::event::{CoreEvent, UserAction};
use crate::guilds::Guilds;
use crate::ids::{EffectId, TimerId};
use crate::session::Session;

/// Channels a category holds at most (`MAX_CHANNELS_PER_CATEGORY`, `C/LimitConstants.ts`).
pub const MAX_CATEGORY_CHANNELS: usize = 50;
/// The title of the refusal (`CATEGORY_FULL_DESCRIPTOR`, `ChannelListContent.tsx:81`).
pub const CATEGORY_FULL_TITLE: &str = msg!("Category full");
/// Its text (`THIS_CATEGORY_ALREADY_CONTAINS_THE_MAXIMUM_OF_CHANNELS_DESCRIPTOR`,
/// `ChannelListContent.tsx:85`), with the limit filled in.
pub const CATEGORY_FULL_TEXT: &str =
    msg!("This category already contains the maximum of 50 channels.");
/// The API error code of that refusal.
const MAX_CATEGORY_CHANNELS_CODE: &str = fluxer_proto::errors::MAX_CATEGORY_CHANNELS;

/// Retries of a transient failure (`GuildCommands.ts` `requestChannelMove`, `retries: 5`).
pub const MAX_RETRIES: u32 = 5;
/// How long the new order is shown without an answer.
pub const PENDING_TIMEOUT: Duration = Duration::from_secs(10);
/// `RestTransport.ts` `RETRYABLE_STATUSES`.
const RETRYABLE_STATUSES: [u16; 8] = [502, 504, 507, 522, 523, 524, 598, 599];

/// A channel or category dropped in the sidebar.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ChannelMove {
    pub channel: Snowflake,
    pub target: MoveTarget,
}

/// Where it was dropped (`ChannelMoveOperation.ts`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MoveTarget {
    /// Above a channel or category: next to it, in its category.
    Before(Snowflake),
    /// Below a channel (in its category) or a category (after its channels).
    After(Snowflake),
    /// Onto a category: into it, at its end.
    IntoCategory(Snowflake),
    /// The space above the first category: out of any category, first.
    NoCategory,
}

/// The order the sidebar shows until the server confirms a drop (spec §6.1).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingMove {
    pub guild_id: Snowflake,
    pub mv: ChannelMove,
    /// The element sent, again on each retry.
    pub position: ChannelPosition,
    /// Retries made so far.
    pub attempts: u32,
    /// The request in flight, if any.
    request: Option<EffectId>,
    /// The 10 s timer of the request in flight.
    timeout: Option<TimerId>,
    /// The timer of the next retry.
    retry: Option<TimerId>,
}

/// One channel as the ordering code sees it.
#[derive(Clone, Copy, Debug)]
struct Node {
    id: Snowflake,
    parent: Option<Snowflake>,
    kind: ChannelType,
    position: i32,
}

impl Node {
    fn is_category(self) -> bool {
        self.kind == ChannelType::GuildCategory
    }

    fn is_voice(self) -> bool {
        self.kind == ChannelType::GuildVoice
    }

    /// `isTextChannel` (`ChannelOrganization.ts`) and rank 0 of `channelLayoutRank`.
    fn is_text(self) -> bool {
        is_text_kind(self.kind)
    }
}

fn is_text_kind(kind: ChannelType) -> bool {
    matches!(
        kind,
        ChannelType::GuildText
            | ChannelType::GuildAnnouncement
            | ChannelType::GuildLink
            | ChannelType::GuildForum
            | ChannelType::GuildMedia
    )
}

/// `channelLayoutRank` (`GuildChannelOrdering.ts`).
fn rank(node: Node) -> u8 {
    if node.is_text() {
        0
    } else if node.is_voice() {
        1
    } else {
        2
    }
}

/// `compareChannelOrdering`: position, then the ids as strings.
fn compare(a: &Node, b: &Node) -> Ordering {
    a.position
        .cmp(&b.position)
        .then_with(|| a.id.0.to_string().cmp(&b.id.0.to_string()))
}

/// The channels of `guild` the sidebar orders: not threads.
fn nodes(guilds: &Guilds, channels: &Channels, guild: Snowflake) -> Vec<Node> {
    let Some(record) = guilds.by_id.get(&guild) else {
        return Vec::new();
    };
    record
        .channels
        .iter()
        .filter_map(|id| channels.by_id.get(id))
        .filter(|channel| channel.guild_id == Some(guild) && is_orderable(channel.r#type))
        .map(|channel| Node {
            id: channel.id,
            parent: channel.parent_id,
            kind: channel.r#type,
            position: channel.position.unwrap_or(0),
        })
        .collect()
}

fn is_orderable(kind: ChannelType) -> bool {
    !matches!(
        kind,
        ChannelType::AnnouncementThread
            | ChannelType::PublicThread
            | ChannelType::PrivateThread
            | ChannelType::Dm
            | ChannelType::GroupDm
            | ChannelType::DmPersonalNotes
    )
}

/// `sortChannelsForOrdering`: the roots by position, each category followed by its children
/// (text-like, then voice, then the rest), then whatever is left.
fn sort_for_ordering(nodes: &[Node]) -> Vec<Node> {
    let ids: HashSet<Snowflake> = nodes.iter().map(|node| node.id).collect();
    let mut roots: Vec<Node> = Vec::new();
    let mut children: HashMap<Snowflake, Vec<Node>> = HashMap::new();
    for node in nodes {
        match node.parent.filter(|parent| ids.contains(parent)) {
            Some(parent) => children.entry(parent).or_default().push(*node),
            None => roots.push(*node),
        }
    }
    roots.sort_by(compare);
    let mut ordered = Vec::with_capacity(nodes.len());
    let mut seen = HashSet::new();
    for root in roots {
        ordered.push(root);
        seen.insert(root.id);
        if !root.is_category() {
            continue;
        }
        if let Some(mut group) = children.remove(&root.id) {
            group.sort_by(|a, b| rank(*a).cmp(&rank(*b)).then_with(|| compare(a, b)));
            for child in group {
                seen.insert(child.id);
                ordered.push(child);
            }
        }
    }
    let mut remaining: Vec<Node> = nodes
        .iter()
        .copied()
        .filter(|node| !seen.contains(&node.id))
        .collect();
    remaining.sort_by(compare);
    ordered.extend(remaining);
    ordered
}

/// `findCategorySpan`: the category's index and the index after its last child.
fn category_span_end(list: &[Node], category: Snowflake) -> Option<usize> {
    let start = list.iter().position(|node| node.id == category)?;
    let mut end = start + 1;
    while end < list.len() && list[end].parent == Some(category) {
        end += 1;
    }
    Some(end)
}

/// `computeChannelMoveBlockIds`: the channel and, for a category, its children.
fn block_ids(nodes: &[Node], target: Snowflake) -> HashSet<Snowflake> {
    let mut ids = HashSet::from([target]);
    if nodes
        .iter()
        .any(|node| node.id == target && node.is_category())
    {
        ids.extend(
            nodes
                .iter()
                .filter(|node| node.parent == Some(target))
                .map(|node| node.id),
        );
    }
    ids
}

/// Where a drop lands, as `DropResult`.
#[derive(Clone, Copy, Debug)]
enum DropAt {
    /// `null-space`.
    NullSpace,
    Before(Snowflake),
    After(Snowflake),
    Inside(Snowflake),
}

/// The drop result the original builds for `target` (`selectChannelReorderResolution`,
/// `NullSpaceDropIndicator.tsx`), or `None` when it refuses the drop
/// (`getChannelDropBlockedReason`; a category is never dropped into a category).
fn drop_at(
    list: &[Node],
    dragged: Node,
    target: MoveTarget,
) -> Option<(DropAt, Option<Snowflake>)> {
    let target_node = |id: Snowflake| list.iter().copied().find(|node| node.id == id);
    let (at, id) = match target {
        MoveTarget::NoCategory => return Some((DropAt::NullSpace, None)),
        MoveTarget::Before(id) => (DropAt::Before(id), id),
        MoveTarget::After(id) => (DropAt::After(id), id),
        MoveTarget::IntoCategory(id) => (DropAt::Inside(id), id),
    };
    let node = target_node(id)?;
    if node.id == dragged.id {
        return None;
    }
    if dragged.is_category() {
        if matches!(at, DropAt::Inside(_)) {
            return None;
        }
        if node.parent.is_some() && !node.is_category() {
            return None;
        }
    } else if dragged.is_voice() {
        if !node.is_category() && !node.is_voice() && !node.is_text() {
            return None;
        }
    } else if node.is_voice() {
        return None;
    }
    let parent = match at {
        DropAt::Inside(category) => {
            if !node.is_category() {
                return None;
            }
            Some(category)
        }
        _ => node.parent,
    };
    Some((at, parent))
}

/// The operation `createChannelMoveOperation` builds: `(parent, preceding sibling,
/// position)`, or `None` for a drop it cannot place or that changes nothing.
fn create_operation(
    nodes: &[Node],
    dragged: Snowflake,
    target: MoveTarget,
) -> Option<(Option<Snowflake>, Option<Snowflake>, i32)> {
    let dragged = nodes.iter().copied().find(|node| node.id == dragged)?;
    let ordered = sort_for_ordering(nodes);
    let (at, target_parent) = drop_at(&ordered, dragged, target)?;
    let is_category = dragged.is_category();
    let in_block =
        |node: &Node| node.id == dragged.id || (is_category && node.parent == Some(dragged.id));
    let base: Vec<Node> = ordered
        .iter()
        .copied()
        .filter(|node| !in_block(node))
        .collect();
    let block: Vec<Node> = ordered
        .iter()
        .copied()
        .filter(|node| in_block(node))
        .collect();
    let mut new_parent = if is_category { None } else { target_parent };
    let mut insert = match at {
        DropAt::NullSpace => {
            new_parent = None;
            0
        }
        DropAt::Before(id) => base.iter().position(|node| node.id == id)?,
        DropAt::After(id) => {
            let index = base.iter().position(|node| node.id == id)?;
            if base[index].is_category() {
                category_span_end(&base, id)?
            } else {
                index + 1
            }
        }
        DropAt::Inside(id) => {
            new_parent = Some(id);
            category_span_end(&base, id)?
        }
    };
    if let Some(parent) = new_parent {
        let siblings: Vec<(usize, Node)> = base
            .iter()
            .copied()
            .enumerate()
            .filter(|(_, node)| node.parent == Some(parent))
            .collect();
        if dragged.is_voice() {
            let last_text = siblings
                .iter()
                .filter(|(_, node)| node.is_text())
                .map(|(index, _)| *index)
                .max();
            let minimum = match last_text {
                Some(index) => index + 1,
                None => base
                    .iter()
                    .position(|node| node.id == parent)
                    .map_or(0, |index| index + 1),
            };
            insert = insert.max(minimum);
        } else if dragged.is_text() {
            let first_voice = siblings
                .iter()
                .filter(|(_, node)| node.is_voice())
                .map(|(index, _)| *index)
                .min();
            if let Some(first_voice) = first_voice {
                insert = insert.min(first_voice);
            }
        }
    }
    let mut list = base;
    let insert = insert.min(list.len());
    list.splice(insert..insert, block);
    let inserted = list.iter().position(|node| node.id == dragged.id)?;
    let preceding = list[..inserted]
        .iter()
        .rev()
        .find(|node| {
            if is_category {
                node.parent.is_none()
            } else {
                node.parent == new_parent
            }
        })
        .map(|node| node.id);
    let current_preceding = ordered
        .iter()
        .position(|node| node.id == dragged.id)
        .and_then(|index| {
            ordered[..index]
                .iter()
                .rev()
                .find(|node| node.parent == dragged.parent)
                .map(|node| node.id)
        });
    if dragged.parent == new_parent && current_preceding == preceding {
        return None;
    }
    let position = position_after(&ordered, dragged.id, new_parent, preceding)?;
    Some((new_parent, preceding, position))
}

/// `computePositionFromPrecedingSiblingId`.
fn position_after(
    ordered: &[Node],
    target: Snowflake,
    parent: Option<Snowflake>,
    preceding: Option<Snowflake>,
) -> Option<i32> {
    let block = block_ids(ordered, target);
    let Some(preceding) = preceding else {
        return Some(0);
    };
    let index = ordered
        .iter()
        .filter(|node| node.parent == parent && !block.contains(&node.id))
        .position(|node| node.id == preceding)?;
    i32::try_from(index + 1).ok()
}

/// `computeGuildChannelReorderPlan`: the order and parents after the server applies
/// `position`, as `(id, parent)` in order, or `None` when the server would refuse it.
fn reorder_plan(
    nodes: &[Node],
    position: &ChannelPosition,
) -> Option<Vec<(Snowflake, Option<Snowflake>)>> {
    let ordered = sort_for_ordering(nodes);
    let target = ordered
        .iter()
        .copied()
        .find(|node| node.id == position.id)?;
    let requested = position.parent_id;
    let desired = if target.is_category() {
        None
    } else {
        requested.unwrap_or(target.parent)
    };
    if target.is_category() && requested.flatten().is_some() {
        return None;
    }
    if let Some(parent) = desired {
        let parent = ordered.iter().find(|node| node.id == parent)?;
        if !parent.is_category() {
            return None;
        }
    }
    let preceding = position.preceding_sibling_id.flatten();
    let preceding_node = match preceding {
        Some(id) => Some(ordered.iter().copied().find(|node| node.id == id)?),
        None => None,
    };
    let block = block_ids(&ordered, target.id);
    if preceding.is_some_and(|id| block.contains(&id)) {
        return None;
    }
    let remaining: Vec<Node> = ordered
        .iter()
        .copied()
        .filter(|node| !block.contains(&node.id))
        .collect();
    let moved: Vec<Node> = ordered
        .iter()
        .copied()
        .filter(|node| block.contains(&node.id))
        .collect();
    if let Some(node) = preceding_node
        && node.parent != desired
    {
        return None;
    }
    let insert = if let Some(node) = preceding_node {
        let index = remaining.iter().position(|other| other.id == node.id)?;
        if node.is_category() {
            category_span_end(&remaining, node.id)?
        } else {
            index + 1
        }
    } else if let Some(parent) = desired {
        remaining.iter().position(|node| node.id == parent)? + 1
    } else {
        0
    };
    let mut list = remaining;
    list.splice(insert..insert, moved);
    Some(
        list.into_iter()
            .map(|node| {
                let parent = if node.id == target.id {
                    desired
                } else {
                    node.parent
                };
                (node.id, parent)
            })
            .collect(),
    )
}

/// The user may drag `channel` (`ChannelItem.tsx` `canDrag`: MANAGE_CHANNELS in that
/// channel, overrides included). "Hide muted channels" does not change it: the original's
/// `canDrag` does not read it, so a drop next to a row it hides is placed as if the row
/// were shown (the operation reads every channel of the guild, shown or not).
#[must_use]
pub fn draggable(app: &App, channel: Snowflake) -> bool {
    app.channels
        .by_id
        .get(&channel)
        .is_some_and(|channel| can_drag(&app.session, &app.guilds, channel))
}

fn can_drag(session: &Session, guilds: &Guilds, channel: &Channel) -> bool {
    channel.guild_id.is_some()
        && is_orderable(channel.r#type)
        && session.user().is_some_and(|user| {
            guilds
                .permissions_in(user.id, channel)
                .contains(Permissions::MANAGE_CHANNELS)
        })
}

/// Whether `dragged` may be dropped on `target`: it is draggable, and the original accepts
/// the drop there (`canChannelDropOnTarget`; a drop that changes nothing is accepted).
#[must_use]
pub fn accepts(app: &App, dragged: Snowflake, target: MoveTarget) -> bool {
    let Some(channel) = app.channels.by_id.get(&dragged) else {
        return false;
    };
    let Some(guild) = channel.guild_id else {
        return false;
    };
    if !can_drag(&app.session, &app.guilds, channel) {
        return false;
    }
    let list = nodes(&app.guilds, &app.channels, guild);
    let Some(node) = list.iter().copied().find(|node| node.id == dragged) else {
        return false;
    };
    drop_at(&list, node, target).is_some()
}

/// The positions request the original builds for `mv`: one element
/// `{id, parent_id, preceding_sibling_id, lock_permissions: false, position}`, or `None`
/// for a drop it refuses, cannot place or that changes nothing. Permissions and limits are
/// the reducer's to check.
#[must_use]
pub fn operation(app: &App, mv: &ChannelMove) -> Option<ChannelPosition> {
    operation_in(&app.guilds, &app.channels, mv)
}

fn operation_in(guilds: &Guilds, channels: &Channels, mv: &ChannelMove) -> Option<ChannelPosition> {
    let guild = channels.by_id.get(&mv.channel)?.guild_id?;
    let list = nodes(guilds, channels, guild);
    let (parent, preceding, position) = create_operation(&list, mv.channel, mv.target)?;
    Some(ChannelPosition::moved(
        mv.channel, parent, preceding, position,
    ))
}

/// The parent and position each channel of `guild` shows with while a drop is pending
/// (positions are indexes into the new order), or `None` when nothing is pending there.
#[must_use]
pub fn pending_layout(
    app: &App,
    guild: Snowflake,
) -> Option<HashMap<Snowflake, (Option<Snowflake>, i32)>> {
    let pending = app
        .admin
        .reorder
        .as_ref()
        .filter(|pending| pending.guild_id == guild)?;
    let list = nodes(&app.guilds, &app.channels, guild);
    let plan = reorder_plan(&list, &pending.position)?;
    Some(
        plan.into_iter()
            .enumerate()
            .map(|(index, (id, parent))| (id, (parent, i32::try_from(index).unwrap_or(i32::MAX))))
            .collect(),
    )
}

/// Channels whose parent is `category`.
fn children_of(
    guilds: &Guilds,
    channels: &Channels,
    guild: Snowflake,
    category: Snowflake,
) -> usize {
    nodes(guilds, channels, guild)
        .iter()
        .filter(|node| node.parent == Some(category))
        .count()
}

/// A failure the original's transport retries: no answer, a 429, or a gateway status.
fn is_transient(error: &CoreError) -> bool {
    match error {
        CoreError::Network(_) | CoreError::RateLimited { .. } => true,
        CoreError::Http { status, .. } => RETRYABLE_STATUSES.contains(status),
        _ => false,
    }
}

/// `computeBackoffMs` without its jitter: 1 s doubled per retry, at most 30 s; a 429 waits
/// what the server asked.
fn retry_delay(error: &CoreError, attempt: u32) -> Duration {
    match error {
        CoreError::RateLimited { retry_after } => *retry_after,
        _ => Duration::from_secs(1u64 << attempt.min(16)).min(Duration::from_secs(30)),
    }
}

fn send(pending: &mut PendingMove, effects: &mut Effects<'_>) {
    pending.request = Some(effects.api(ApiRequest::UpdateChannelPositions {
        guild_id: pending.guild_id,
        positions: vec![pending.position],
    }));
    pending.timeout = Some(effects.schedule(PENDING_TIMEOUT));
    pending.retry = None;
}

pub(crate) fn reduce(
    admin: &mut Admin,
    event: &CoreEvent,
    ctx: &AdminCtx<'_>,
    _confirm: &mut Option<Confirm>,
    effects: &mut Effects<'_>,
) {
    match event {
        CoreEvent::User(UserAction::Admin(AdminAction::MoveChannel(mv))) => {
            drop_channel(admin, mv, ctx, effects);
        }
        CoreEvent::Gateway(fluxer_proto::GatewayEvent::ChannelUpdateBulk { channels }) => {
            if admin.reorder.as_ref().is_some_and(|pending| {
                channels
                    .iter()
                    .any(|channel| channel.id == pending.mv.channel)
            }) {
                admin.reorder = None;
            }
        }
        CoreEvent::EffectFailed { id, error } => {
            let Some(pending) = admin.reorder.as_mut() else {
                return;
            };
            if pending.request != Some(*id) {
                return;
            }
            pending.request = None;
            pending.timeout = None;
            if is_transient(error) && pending.attempts < MAX_RETRIES {
                let delay = retry_delay(error, pending.attempts);
                pending.attempts += 1;
                pending.retry = Some(effects.schedule(delay));
                return;
            }
            admin.reorder = None;
            if let CoreError::Http {
                code: Some(code), ..
            } = error
                && code == MAX_CATEGORY_CHANNELS_CODE
            {
                admin.error = Some(t(CATEGORY_FULL_TEXT).to_owned());
            }
        }
        CoreEvent::Timer(id) => {
            let Some(pending) = admin.reorder.as_mut() else {
                return;
            };
            if pending.retry == Some(*id) {
                send(pending, effects);
            } else if pending.timeout == Some(*id) {
                admin.reorder = None;
            }
        }
        _ => {}
    }
}

/// A drop: checked as the original (permission, its operation, the category limit), then
/// sent and shown at once.
fn drop_channel(
    admin: &mut Admin,
    mv: &ChannelMove,
    ctx: &AdminCtx<'_>,
    effects: &mut Effects<'_>,
) {
    let Some(channel) = ctx.channels.by_id.get(&mv.channel) else {
        return;
    };
    let Some(guild_id) = channel.guild_id else {
        return;
    };
    if !can_drag(ctx.session, ctx.guilds, channel) {
        return;
    }
    let Some(position) = operation_in(ctx.guilds, ctx.channels, mv) else {
        return;
    };
    if let Some(Some(parent)) = position.parent_id
        && channel.parent_id != Some(parent)
        && children_of(ctx.guilds, ctx.channels, guild_id, parent) >= MAX_CATEGORY_CHANNELS
    {
        admin.error = Some(t(CATEGORY_FULL_TEXT).to_owned());
        return;
    }
    let mut pending = PendingMove {
        guild_id,
        mv: *mv,
        position,
        attempts: 0,
        request: None,
        timeout: None,
        retry: None,
    };
    send(&mut pending, effects);
    admin.reorder = Some(pending);
}
