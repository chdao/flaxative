//! The member list's Activity section by game (#1536, Charles 2026-12-02: "if the users are
//! all playing the same game, have a single card that shows all the people (and their timer)
//! as a list of name"): which players share a game, and in which order the cards and their
//! rows come.
//!
//! - **The same game.** Two players play the same game when their activities carry the same
//!   stored icon ([`PlayKey::Icon`]: its source and hash, the strongest identity a viewer has:
//!   the server attaches it per Steam app, and another user's app id never reaches a viewer),
//!   so two names the server stores one icon for are one game. Without an icon (a hand-added
//!   game, a server without game icons, an icon not looked up yet) the exact name is the key
//!   ([`PlayKey::Name`]). A player without an icon whose game's name is exactly that of one
//!   icon group joins it (the own game before its lookup answered, an older client's
//!   activity); when two icon groups have that name, they stay apart and the player keeps a
//!   group of the name.
//! - **Order.** Inside a group, the longest playing first (the earliest start), those without
//!   a start last, then by member name, then by user id. The groups: the most players first;
//!   among as many, the group whose first player started most recently first and those
//!   without a start last (the order today's one-player cards have, so a section of single
//!   cards is unchanged), then by the first player's name, then by their id. The order
//!   depends on the players only, never on the order they are given in.
//! - **Each player once**: a user given twice (a stale list with them in two groups) counts
//!   at their first place.
//!
//! Nothing here reads a clock, and no `Debug` names a game or a hash.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::collections::HashSet;
use std::fmt;

use fluxer_proto::models::{GameIcon, IconHash, IconSource};
use fluxer_proto::{Snowflake, Timestamp};

/// What makes two players' games the same game (module docs). Its `Debug` prints
/// `PlayKey::Icon` or `PlayKey::Name`, never the hash or the name.
#[derive(Clone, PartialEq, Eq, Hash)]
pub enum PlayKey {
    /// The stored icon the server attached: its source and hash.
    Icon(IconSource, IconHash),
    /// The game's name, exactly.
    Name(String),
}

impl fmt::Debug for PlayKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Icon(..) => f.write_str("PlayKey::Icon"),
            Self::Name(_) => f.write_str("PlayKey::Name"),
        }
    }
}

impl PlayKey {
    /// The key of a game named `game` whose activity carries `icon`.
    #[must_use]
    pub fn of(game: &str, icon: Option<&GameIcon>) -> Self {
        match icon {
            Some(icon) => Self::Icon(icon.source, icon.hash),
            None => Self::Name(game.to_owned()),
        }
    }
}

/// One player as [`group`] reads them.
#[derive(Clone, Copy)]
pub struct Player<'a> {
    pub user_id: Snowflake,
    /// The member's name as the list shows it (a tie-break only).
    pub member_name: &'a str,
    /// The game's name as their activity carries it.
    pub game: &'a str,
    /// [`PlayKey::of`] their game.
    pub key: &'a PlayKey,
    /// Since when they play, when they share a start (and it is shown).
    pub since: Option<Timestamp>,
}

impl fmt::Debug for Player<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Player")
            .field("user_id", &self.user_id)
            .field("key", &self.key)
            .field("since", &self.since)
            .finish_non_exhaustive()
    }
}

/// The players of one game, as indexes into what [`group`] was given, in the group's order
/// (the longest playing first). Never empty.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlayGroup {
    /// The group's key: the icon's when any of its players has the icon.
    pub key: PlayKey,
    /// The players, by index.
    pub players: Vec<usize>,
}

/// `players` by game, in the section's order (module docs).
#[must_use]
pub fn group(players: &[Player<'_>]) -> Vec<PlayGroup> {
    // Each user once, at their first place.
    let mut seen = HashSet::new();
    let unique: Vec<usize> = (0..players.len())
        .filter(|&index| seen.insert(players[index].user_id))
        .collect();
    // The icon groups' keys by game name: a name shared by two icon groups maps to `None`.
    let mut icon_of_name: HashMap<&str, Option<&PlayKey>> = HashMap::new();
    for &index in &unique {
        let player = &players[index];
        if matches!(player.key, PlayKey::Icon(..)) {
            icon_of_name
                .entry(player.game)
                .and_modify(|known| {
                    if known.is_some_and(|known| known != player.key) {
                        *known = None;
                    }
                })
                .or_insert(Some(player.key));
        }
    }
    let mut by_key: HashMap<&PlayKey, Vec<usize>> = HashMap::new();
    let mut order: Vec<&PlayKey> = Vec::new();
    for &index in &unique {
        let player = &players[index];
        let key = match player.key {
            PlayKey::Name(name) => icon_of_name
                .get(name.as_str())
                .copied()
                .flatten()
                .unwrap_or(player.key),
            PlayKey::Icon(..) => player.key,
        };
        by_key
            .entry(key)
            .or_insert_with(|| {
                order.push(key);
                Vec::new()
            })
            .push(index);
    }
    let mut groups: Vec<PlayGroup> = order
        .into_iter()
        .map(|key| {
            let mut members = by_key.remove(key).unwrap_or_default();
            members.sort_by(|&a, &b| row_order(&players[a], &players[b]));
            PlayGroup {
                key: key.clone(),
                players: members,
            }
        })
        .collect();
    groups.sort_by(|a, b| {
        let (first_a, first_b) = (&players[a.players[0]], &players[b.players[0]]);
        b.players
            .len()
            .cmp(&a.players.len())
            // `Some` before `None`, the later start first.
            .then_with(|| first_b.since.cmp(&first_a.since))
            .then_with(|| first_a.member_name.cmp(first_b.member_name))
            .then_with(|| first_a.user_id.cmp(&first_b.user_id))
    });
    groups
}

/// Inside a group: the earliest start first, no start last, then by name, then by id.
fn row_order(a: &Player<'_>, b: &Player<'_>) -> Ordering {
    let started = match (a.since, b.since) {
        (Some(a), Some(b)) => a.cmp(&b),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    };
    started
        .then_with(|| a.member_name.cmp(b.member_name))
        .then_with(|| a.user_id.cmp(&b.user_id))
}
