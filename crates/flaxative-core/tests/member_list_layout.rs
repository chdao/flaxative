//! The rows of a member list (`member_list::layout`, #195) against a brute-force walk over the
//! groups, the way the original's `buildMemberListLayout` lays them out.

use flaxative_core::member_list::layout::{Layout, MAX_ROWS, RowKind};
use fluxer_proto::gateway::MemberListGroup;
use proptest::prelude::*;

fn groups(counts: &[u64]) -> Vec<MemberListGroup> {
    counts
        .iter()
        .enumerate()
        .map(|(index, count)| MemberListGroup {
            id: format!("{}", 1_000 + index),
            count: *count,
        })
        .collect()
}

/// What the walk says about one row: its kind and the headers above it.
fn walk(counts: &[u64], member_count: u64, row: u64) -> (RowKind, u64) {
    if counts.is_empty() {
        let kind = if row < member_count.min(MAX_ROWS) {
            RowKind::Member { group: 0, nth: row }
        } else {
            RowKind::Past
        };
        return (kind, 0);
    }
    let mut at = 0u64;
    let mut headers = 0u64;
    for (group, count) in counts.iter().enumerate() {
        if *count == 0 {
            continue;
        }
        if at >= MAX_ROWS || row < at {
            break;
        }
        if row == at {
            return (RowKind::Header { group }, headers);
        }
        headers += 1;
        if row - at <= *count && row < MAX_ROWS {
            return (
                RowKind::Member {
                    group,
                    nth: row - at - 1,
                },
                headers,
            );
        }
        at = at.saturating_add(count.saturating_add(1));
    }
    (RowKind::Past, headers)
}

fn walk_total(counts: &[u64], member_count: u64) -> u64 {
    if counts.is_empty() {
        return member_count.min(MAX_ROWS);
    }
    counts
        .iter()
        .filter(|count| **count > 0)
        .map(|count| count.saturating_add(1))
        .fold(0u64, u64::saturating_add)
        .min(MAX_ROWS)
}

fn walk_header_row(counts: &[u64], group: usize) -> Option<u64> {
    let count = *counts.get(group)?;
    if count == 0 {
        return None;
    }
    let row = counts[..group]
        .iter()
        .filter(|count| **count > 0)
        .map(|count| count.saturating_add(1))
        .fold(0u64, u64::saturating_add);
    (row < MAX_ROWS).then_some(row)
}

fn check(counts: &[u64], member_count: u64) {
    let layout = Layout::of(&groups(counts), member_count);
    let total = walk_total(counts, member_count);
    assert_eq!(layout.total_rows(), total, "{counts:?}");
    assert_eq!(layout.counts(), counts);
    let tail = total.saturating_sub(5_000).max(5_000);
    let rows = (0..5_000u64).chain(tail..total.saturating_add(3));
    for row in rows {
        let (kind, headers) = walk(counts, member_count, row);
        assert_eq!(layout.kind(row), kind, "row {row} of {counts:?}");
        assert_eq!(
            layout.headers_before(row),
            headers,
            "headers before {row} of {counts:?}"
        );
    }
    assert_eq!(layout.kind(u64::MAX), RowKind::Past);
    for group in 0..=counts.len() {
        assert_eq!(
            layout.header_row(group),
            walk_header_row(counts, group),
            "group {group} of {counts:?}"
        );
    }
}

fn a_count() -> impl Strategy<Value = u64> {
    prop_oneof![Just(0u64), Just(1u64), 0u64..50, 0u64..3_000, 0u64..60_000]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]

    #[test]
    fn layout_matches_a_walk(
        counts in prop_oneof![
            Just(Vec::new()),
            prop::collection::vec(a_count(), 1..=1),
            prop::collection::vec(a_count(), 0..=6),
            prop::collection::vec(a_count(), 40..=40),
        ],
        member_count in prop_oneof![Just(0u64), 0u64..3_000, 0u64..200_000],
    ) {
        check(&counts, member_count);
    }
}

#[test]
fn layout_matches_a_walk_at_the_edges() {
    check(&[], 0);
    check(&[], 2_000);
    check(&[], 150_000);
    check(&[0, 0, 0], 12);
    check(&[1], 1);
    check(&[0, 5, 0, 3, 0], 8);
    check(&[3, 120, 0, 2_500, 377], 3_000);
    check(
        &(0..40).map(|group| (group * 37) % 61).collect::<Vec<_>>(),
        0,
    );
    check(&[99_998, 5], 0);
    check(&[99_999, 5], 0);
    check(&[100_000, 5], 0);
}

#[test]
fn headers_shift_the_rows() {
    let layout = Layout::of(&groups(&[2, 0, 3]), 5);
    let kinds: Vec<RowKind> = (0..8).map(|row| layout.kind(row)).collect();
    assert_eq!(
        kinds,
        vec![
            RowKind::Header { group: 0 },
            RowKind::Member { group: 0, nth: 0 },
            RowKind::Member { group: 0, nth: 1 },
            RowKind::Header { group: 2 },
            RowKind::Member { group: 2, nth: 0 },
            RowKind::Member { group: 2, nth: 1 },
            RowKind::Member { group: 2, nth: 2 },
            RowKind::Past,
        ]
    );
    assert_eq!(layout.total_rows(), 7);
    assert_eq!(layout.header_row(0), Some(0));
    assert_eq!(layout.header_row(1), None, "a group of 0 takes no row");
    assert_eq!(layout.header_row(2), Some(3));
    assert_eq!(layout.headers_before(3), 1);
    assert_eq!(layout.headers_before(4), 2);
    assert_eq!(layout.headers_before(100), 2);
}

#[test]
fn layout_saturates_and_stops_at_100_001() {
    for counts in [
        vec![u64::MAX],
        vec![u64::MAX, u64::MAX, 3],
        vec![5, u64::MAX, 7],
        vec![u64::MAX - 1, 1],
    ] {
        let layout = Layout::of(&groups(&counts), u64::MAX);
        assert_eq!(layout.total_rows(), MAX_ROWS, "{counts:?}");
        assert_eq!(layout.kind(MAX_ROWS), RowKind::Past);
        assert_eq!(layout.kind(u64::MAX), RowKind::Past);
        assert!(matches!(
            layout.kind(MAX_ROWS - 1),
            RowKind::Member { .. } | RowKind::Header { .. }
        ));
        assert!(layout.headers_before(u64::MAX) <= counts.len() as u64);
    }
    let without_groups = Layout::of(&[], u64::MAX);
    assert_eq!(without_groups.total_rows(), MAX_ROWS);
    assert_eq!(
        without_groups.kind(100_000),
        RowKind::Member {
            group: 0,
            nth: 100_000
        }
    );
    assert_eq!(without_groups.kind(100_001), RowKind::Past);
}
