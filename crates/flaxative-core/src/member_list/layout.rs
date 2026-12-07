//! The rows of a member list, from its groups (spec §3.2, §7.1): the fork's web client's
//! `buildMemberListLayout` and `getTotalRowsFromLayout` (`member/utils/MemberListLayout.ts`),
//! without a table of rows. Each group with members takes a header row and then a row per
//! member; a group with a count of 0 takes no row. A list without groups has no header and a
//! row per member.
//!
//! A [`Layout`] is built when a list update is applied, never per frame, and answers every
//! question by binary search over the groups (`O(log groups)`). Counts from the server are
//! added with saturation and the list stops at [`MAX_ROWS`] rows (D11: no range may end past
//! row 100,000, so later rows could never load).

use fluxer_proto::gateway::{MEMBER_LIST_RANGE_MAX_END, MemberListGroup};

/// The most rows a list is laid out with: rows `0..=100_000` (D11).
pub const MAX_ROWS: u64 = MEMBER_LIST_RANGE_MAX_END + 1;

/// Where each row of a member list is: see the [module documentation](self).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layout {
    /// Each group's member count, in list order, groups of 0 included.
    counts: Vec<u64>,
    /// The header row of each group with members, ascending, cut at [`MAX_ROWS`].
    header_rows: Vec<u64>,
    /// The group (an index into `counts`) of each entry of `header_rows`.
    header_groups: Vec<usize>,
    /// Whether the list has groups (else every row is a member row).
    grouped: bool,
    /// The rows of the list, at most [`MAX_ROWS`].
    total: u64,
}

/// What a row of a [`Layout`] is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowKind {
    /// The header of group `group` (an index into [`Layout::counts`]).
    Header { group: usize },
    /// The `nth` member (from 0) of group `group`. In a list without groups, `group` is 0 and
    /// `nth` is the row.
    Member { group: usize, nth: u64 },
    /// Past the end of the list.
    Past,
}

impl Layout {
    /// The layout of a list with `groups`, in list order (counts of 0 take no row), or of
    /// `member_count` rows when there are no groups.
    #[must_use]
    pub fn of(groups: &[MemberListGroup], member_count: u64) -> Self {
        if groups.is_empty() {
            return Self {
                total: member_count.min(MAX_ROWS),
                ..Self::default()
            };
        }
        let counts: Vec<u64> = groups.iter().map(|group| group.count).collect();
        let mut header_rows = Vec::new();
        let mut header_groups = Vec::new();
        let mut row = 0u64;
        for (group, count) in counts.iter().enumerate() {
            if *count == 0 {
                continue;
            }
            if row >= MAX_ROWS {
                break;
            }
            header_rows.push(row);
            header_groups.push(group);
            row = row.saturating_add(count.saturating_add(1));
        }
        Self {
            counts,
            header_rows,
            header_groups,
            grouped: true,
            total: row.min(MAX_ROWS),
        }
    }

    /// The rows of the list: each group's header and members, or the member count of a list
    /// without groups; at most [`MAX_ROWS`].
    #[must_use]
    pub fn total_rows(&self) -> u64 {
        self.total
    }

    /// What `row` is.
    #[must_use]
    pub fn kind(&self, row: u64) -> RowKind {
        if row >= self.total {
            return RowKind::Past;
        }
        if !self.grouped {
            return RowKind::Member { group: 0, nth: row };
        }
        // `header_rows[0]` is 0, so at least one header is at or above any row.
        let at = self.header_rows.partition_point(|header| *header <= row);
        let Some(index) = at.checked_sub(1) else {
            return RowKind::Past;
        };
        let header = self.header_rows[index];
        let group = self.header_groups[index];
        if row == header {
            RowKind::Header { group }
        } else {
            RowKind::Member {
                group,
                nth: row - header - 1,
            }
        }
    }

    /// How many header rows lie above `row` (and inside the list).
    #[must_use]
    pub fn headers_before(&self, row: u64) -> u64 {
        let row = row.min(self.total);
        self.header_rows.partition_point(|header| *header < row) as u64
    }

    /// The header row of group `group`; `None` for a group without members, one past the
    /// list's last row, or one the list does not have.
    #[must_use]
    pub fn header_row(&self, group: usize) -> Option<u64> {
        let index = self.header_groups.binary_search(&group).ok()?;
        Some(self.header_rows[index]).filter(|row| *row < self.total)
    }

    /// Each group's member count, in list order (groups of 0 included). Empty for a list
    /// without groups.
    #[must_use]
    pub fn counts(&self) -> &[u64] {
        &self.counts
    }
}
