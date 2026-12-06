//! The Activity section by game (#1536, `games::groups`): the same stored icon is one game
//! whatever the names, an unknown game groups by its exact name, a player without an icon
//! joins the one icon group of their game's name, each user once; the order of the groups and
//! of their rows, independent of the input's order; a group that loses players shrinks to a
//! group of one; and a large hostile input stays linear and deterministic. Made-up games and
//! hashes only.

use flaxative_core::games::groups::{self, PlayGroup, PlayKey, Player};
use fluxer_proto::models::{GameIcon, IconHash, IconSource};
use fluxer_proto::{Snowflake, Timestamp};

fn ts(minutes_ago: i64) -> Option<Timestamp> {
    Timestamp::from_unix_millis(1_800_000_000_000 - minutes_ago * 60_000)
}

fn icon(hash: &str) -> GameIcon {
    GameIcon {
        source: IconSource::Steam,
        hash: IconHash::parse(hash).expect("a hash"),
        cover: None,
    }
}

const QUEST: &str = "3f9c0a7d12e4b8a6";
const RACER: &str = "0123456789abcdef";

/// A player row: id, member name, game, icon hash, minutes played.
struct Row {
    id: u64,
    name: &'static str,
    game: &'static str,
    icon: Option<&'static str>,
    played: Option<i64>,
}

const fn row(
    id: u64,
    name: &'static str,
    game: &'static str,
    icon: Option<&'static str>,
    played: Option<i64>,
) -> Row {
    Row {
        id,
        name,
        game,
        icon,
        played,
    }
}

/// The groups of `rows` as lists of user ids.
fn grouped(rows: &[Row]) -> Vec<Vec<u64>> {
    groups_of(rows).1
}

fn groups_of(rows: &[Row]) -> (Vec<PlayGroup>, Vec<Vec<u64>>) {
    let keys: Vec<PlayKey> = rows
        .iter()
        .map(|row| PlayKey::of(row.game, row.icon.map(icon).as_ref()))
        .collect();
    let players: Vec<Player<'_>> = rows
        .iter()
        .zip(&keys)
        .map(|(row, key)| Player {
            user_id: Snowflake(row.id),
            member_name: row.name,
            game: row.game,
            key,
            since: row.played.and_then(ts),
        })
        .collect();
    let groups = groups::group(&players);
    let ids = groups
        .iter()
        .map(|group| group.players.iter().map(|&i| rows[i].id).collect())
        .collect();
    (groups, ids)
}

#[test]
fn the_same_icon_is_one_game_whatever_the_names() {
    let rows = [
        row(1, "Ada", "Example Quest", Some(QUEST), Some(10)),
        row(2, "Bea", "Example Quest: Remastered", Some(QUEST), Some(20)),
        row(3, "Cy", "Example Racer", Some(RACER), Some(5)),
    ];
    let (groups, ids) = groups_of(&rows);
    assert_eq!(ids, [vec![2, 1], vec![3]]);
    assert_eq!(
        groups[0].key,
        PlayKey::Icon(IconSource::Steam, IconHash::parse(QUEST).expect("hash"))
    );
}

#[test]
fn an_unknown_game_groups_by_its_exact_name() {
    let rows = [
        row(1, "Ada", "Example Farm", None, Some(10)),
        row(2, "Bea", "Example Farm", None, Some(20)),
        row(3, "Cy", "example farm", None, Some(30)),
        row(4, "Dee", "Example Farm ", None, Some(40)),
    ];
    // "example farm" and "Example Farm " are other names: groups of their own.
    assert_eq!(grouped(&rows), [vec![2, 1], vec![3], vec![4]]);
}

#[test]
fn a_player_without_an_icon_joins_the_one_icon_group_of_their_game() {
    let rows = [
        row(1, "Ada", "Example Quest", Some(QUEST), Some(10)),
        row(2, "Me", "Example Quest", None, Some(20)),
    ];
    let (groups, ids) = groups_of(&rows);
    assert_eq!(ids, [vec![2, 1]]);
    assert!(matches!(groups[0].key, PlayKey::Icon(..)));
    // Two icon groups with that name: ambiguous, the player keeps a group of the name.
    let rows = [
        row(1, "Ada", "Example Quest", Some(QUEST), Some(10)),
        row(2, "Bea", "Example Quest", Some(RACER), Some(20)),
        row(3, "Me", "Example Quest", None, Some(30)),
    ];
    let (groups, ids) = groups_of(&rows);
    assert_eq!(ids, [vec![1], vec![2], vec![3]]);
    assert_eq!(groups[2].key, PlayKey::Name("Example Quest".to_owned()));
}

#[test]
fn a_single_player_stays_a_group_of_one() {
    let rows = [row(1, "Ada", "Example Quest", Some(QUEST), Some(10))];
    assert_eq!(grouped(&rows), [vec![1]]);
    assert!(grouped(&[]).is_empty());
}

#[test]
fn each_user_once_at_their_first_place() {
    let rows = [
        row(1, "Ada", "Example Quest", Some(QUEST), Some(10)),
        row(1, "Ada", "Example Racer", Some(RACER), Some(99)),
        row(2, "Bea", "Example Quest", Some(QUEST), Some(5)),
    ];
    assert_eq!(grouped(&rows), [vec![1, 2]]);
}

#[test]
fn groups_by_size_then_most_recent_start_rows_by_longest_playing() {
    let rows = [
        // One player of a racer, started 1 min ago.
        row(1, "Ada", "Example Racer", Some(RACER), Some(1)),
        // Three of a farm: one without a start, two with.
        row(2, "Bea", "Example Farm", None, None),
        row(3, "Cy", "Example Farm", None, Some(5)),
        row(4, "Dee", "Example Farm", None, Some(50)),
        // Two of a quest.
        row(5, "Eve", "Example Quest", Some(QUEST), Some(30)),
        row(6, "Fay", "Example Quest", Some(QUEST), Some(3)),
        // One of a glider, started 2 min ago; one of a puzzle without a start.
        row(7, "Gus", "Example Glider", None, Some(2)),
        row(8, "Hal", "Example Puzzle", None, None),
    ];
    assert_eq!(
        grouped(&rows),
        [
            vec![4, 3, 2],
            vec![5, 6],
            // Singles as today's cards: the most recent start first, no start last.
            vec![1],
            vec![7],
            vec![8],
        ]
    );
}

#[test]
fn ties_go_by_name_then_id() {
    // Rows: the same start, then by member name, then by id.
    let rows = [
        row(3, "Bea", "Example Farm", None, Some(10)),
        row(2, "Ada", "Example Farm", None, Some(10)),
        row(1, "Bea", "Example Farm", None, Some(10)),
        row(4, "Ann", "Example Farm", None, None),
        row(5, "Abe", "Example Farm", None, None),
    ];
    assert_eq!(grouped(&rows), [vec![2, 1, 3, 5, 4]]);
    // Groups: as many players and the same start, then by the first player's name (as
    // today's one-player cards), then by their id.
    let rows = [
        row(2, "Bea", "Example Ark", None, Some(10)),
        row(1, "Ada", "Example Zoo", None, Some(10)),
        row(5, "Ada", "Example Elm", None, Some(10)),
        row(4, "Dee", "Example Mine", None, None),
        row(3, "Cy", "Example Mine", Some(QUEST), None),
    ];
    assert_eq!(grouped(&rows), [vec![3, 4], vec![1], vec![5], vec![2]]);
}

#[test]
fn the_order_does_not_depend_on_the_input_order() {
    let rows = vec![
        row(1, "Ada", "Example Racer", Some(RACER), Some(1)),
        row(2, "Bea", "Example Farm", None, None),
        row(3, "Cy", "Example Farm", None, Some(5)),
        row(4, "Dee", "Example Farm", None, Some(5)),
        row(5, "Eve", "Example Quest", Some(QUEST), Some(30)),
        row(6, "Fay", "Example Quest", None, Some(3)),
        row(7, "Gus", "Example Glider", None, Some(1)),
    ];
    let forward = grouped(&rows);
    let mut reversed = rows;
    reversed.reverse();
    assert_eq!(grouped(&reversed), forward);
}

#[test]
fn a_player_who_leaves_leaves_the_group_and_one_left_is_a_single() {
    let mut rows = vec![
        row(1, "Ada", "Example Quest", Some(QUEST), Some(10)),
        row(2, "Bea", "Example Quest", Some(QUEST), Some(20)),
        row(3, "Cy", "Example Racer", Some(RACER), Some(1)),
    ];
    assert_eq!(grouped(&rows), [vec![2, 1], vec![3]]);
    rows.remove(1);
    // Two singles: the most recent start first.
    assert_eq!(grouped(&rows), [vec![3], vec![1]]);
}

#[test]
fn hundreds_of_players_and_long_names_stay_bounded() {
    let long: &'static str = Box::leak("Ω".repeat(10_000).into_boxed_str());
    let games: Vec<&'static str> = (0..300)
        .map(|n| &*Box::leak(format!("Example Game {n}").into_boxed_str()))
        .collect();
    let mut rows: Vec<Row> = (0..2_000_u64)
        .map(|id| {
            let game = if id % 2 == 0 {
                "Example Quest"
            } else {
                games[usize::try_from(id / 2).expect("small") % games.len()]
            };
            row(
                id + 1,
                long,
                game,
                None,
                Some(i64::try_from(id % 97).expect("small")),
            )
        })
        .collect();
    rows.push(row(5_000, long, long, None, None));
    let started = std::time::Instant::now();
    let ids = grouped(&rows);
    assert!(started.elapsed() < std::time::Duration::from_secs(2));
    // Every player once.
    let mut all: Vec<u64> = ids.iter().flatten().copied().collect();
    all.sort_unstable();
    all.dedup();
    assert_eq!(all.len(), rows.len());
    // The 1 000 quest players first, longest playing first.
    assert_eq!(ids[0].len(), 1_000);
    assert_eq!(ids.len(), 1 + 300 + 1);
    let mut reversed = rows;
    reversed.reverse();
    assert_eq!(grouped(&reversed), ids);
}

#[test]
fn a_key_names_no_game_in_its_debug() {
    let key = PlayKey::of("Example Quest", None);
    assert_eq!(format!("{key:?}"), "PlayKey::Name");
    let key = PlayKey::of("Example Quest", Some(&icon(QUEST)));
    assert_eq!(format!("{key:?}"), "PlayKey::Icon");
    let player = Player {
        user_id: Snowflake(1),
        member_name: "Ada",
        game: "Example Quest",
        key: &key,
        since: None,
    };
    let shown = format!("{player:?}");
    assert!(
        !shown.contains("Quest") && !shown.contains("Ada"),
        "{shown}"
    );
}
