//! The op 14 ranges of a member list, in rows: the fork's web client's
//! `member/utils/MemberListRangeUtils.ts` (`normalizeMemberListRanges`,
//! `buildMemberListRangeWindow`) as `ChannelMembers.tsx`'s `commitRangeUpdate` composes them
//! (spec §3.3, §6.2). Pure: no state, no clock.
//!
//! A range is built only by [`window`] and [`normalize`], so that whatever the UI or the
//! server says, a request never holds more than [`MEMBER_LIST_MAX_RANGES`] ranges of at most
//! [`MEMBER_LIST_RANGE_ROWS`] rows, none ending past [`MEMBER_LIST_RANGE_MAX_END`].
//! `fixtures/member_list/ranges/` holds what the original computes for the same inputs
//! (`tools/member-list/range-fixtures.mjs`).

use fluxer_proto::gateway::{
    MEMBER_LIST_MAX_RANGES, MEMBER_LIST_RANGE_MAX_END, MEMBER_LIST_RANGE_ROWS, MemberListRange,
};

/// The range every subscription holds (`RESIDENT_SUBSCRIPTION_RANGE`).
pub const RESIDENT: MemberListRange = MemberListRange(0, MEMBER_LIST_RANGE_ROWS - 1);
/// The most rows asked for either side of the viewport (D13).
pub const MAX_BUFFER_ROWS: u16 = 256;
/// The most rows a viewport is taken to show (D13).
pub const MAX_VISIBLE_SPAN: u64 = 700;

/// `MEMBER_LIST_RANGE_MAX_SPAN`: a range's `end - start` at most.
const MAX_SPAN: u64 = MEMBER_LIST_RANGE_ROWS - 1;

/// `normalizeMemberListRanges`: each range sanitised (a start past
/// [`MEMBER_LIST_RANGE_MAX_END`] drops it, an end is cut to it, an end below its start is
/// raised to it), sorted, merged where they touch or overlap, cut into spans of
/// [`MEMBER_LIST_RANGE_ROWS`] rows from each merged run's start, at most
/// [`MEMBER_LIST_MAX_RANGES`] (the rest dropped).
#[must_use]
pub fn normalize(ranges: &[MemberListRange]) -> Vec<MemberListRange> {
    let mut clean: Vec<(u64, u64)> = ranges.iter().filter_map(|range| sanitize(*range)).collect();
    clean.sort_by_key(|(start, _)| *start);
    let mut out = Vec::new();
    let mut runs = clean.into_iter();
    let Some((mut run_start, mut run_end)) = runs.next() else {
        return out;
    };
    for (start, end) in runs {
        if start <= run_end.saturating_add(1) {
            run_end = run_end.max(end);
            continue;
        }
        push_by_span(&mut out, run_start, run_end);
        run_start = start;
        run_end = end;
    }
    push_by_span(&mut out, run_start, run_end);
    out
}

/// `sanitizeMemberListRange`.
fn sanitize(MemberListRange(start, end): MemberListRange) -> Option<(u64, u64)> {
    if start > MEMBER_LIST_RANGE_MAX_END {
        return None;
    }
    Some((start, end.max(start).min(MEMBER_LIST_RANGE_MAX_END)))
}

/// `pushMemberListRangeBySpan`.
fn push_by_span(out: &mut Vec<MemberListRange>, start: u64, end: u64) {
    let mut chunk = start;
    while chunk <= end && out.len() < MEMBER_LIST_MAX_RANGES {
        let chunk_end = end.min(chunk.saturating_add(MAX_SPAN));
        out.push(MemberListRange(chunk, chunk_end));
        if chunk_end == u64::MAX {
            break;
        }
        chunk = chunk_end + 1;
    }
}

/// The ranges for a viewport showing rows `first` to `last` with `buffer` rows wanted either
/// side, in a list of `total` rows (`None` before a list): `[RESIDENT] ++
/// buildMemberListRangeWindow`, normalised (spec §6.2). An unknown total and a total of 0 both
/// give `[RESIDENT]`.
///
/// The arguments are clamped first (spec §6.1, D13): `last` to at least `first` and to at most
/// [`MAX_VISIBLE_SPAN`] rows from it, `buffer` to [`MAX_BUFFER_ROWS`].
#[must_use]
pub fn window(first: u64, last: u64, buffer: u16, total: Option<u64>) -> Vec<MemberListRange> {
    let Some(total) = total.filter(|total| *total > 0) else {
        return vec![RESIDENT];
    };
    let buffer = u64::from(buffer.min(MAX_BUFFER_ROWS));
    let last = last
        .max(first)
        .min(first.saturating_add(MAX_VISIBLE_SPAN - 1));
    // `resolveVisibleRowBounds`.
    let start = first.saturating_sub(buffer);
    let unclamped_end = start.max(last.saturating_add(buffer));
    // `buildMemberListRangeWindow`, without overscan pages.
    let end = unclamped_end.min(total - 1);
    let max_page = (total - 1) / MEMBER_LIST_RANGE_ROWS;
    let first_page = (start / MEMBER_LIST_RANGE_ROWS).min(max_page);
    let last_page = first_page.max(end / MEMBER_LIST_RANGE_ROWS).min(max_page);
    let mut ranges = vec![RESIDENT];
    for page in first_page..=last_page {
        let page_start = page.saturating_mul(MEMBER_LIST_RANGE_ROWS);
        if page_start > MEMBER_LIST_RANGE_MAX_END {
            break;
        }
        ranges.push(MemberListRange(page_start, page_start + MAX_SPAN));
    }
    normalize(&ranges)
}

/// Whether `row` lies in one of `ranges`.
#[must_use]
pub fn contains(ranges: &[MemberListRange], row: u64) -> bool {
    ranges
        .iter()
        .any(|MemberListRange(start, end)| (*start..=*end).contains(&row))
}

/// The rows of `a` that no range of `b` holds, as ranges in `a`'s order. `a` and `b` are taken
/// as given (normalised or not, page-aligned or not); a piece of `a` is never merged with
/// another.
#[must_use]
pub fn without(a: &[MemberListRange], b: &[MemberListRange]) -> Vec<MemberListRange> {
    let mut cuts: Vec<(u64, u64)> = b
        .iter()
        .filter(|MemberListRange(start, end)| start <= end)
        .map(|MemberListRange(start, end)| (*start, *end))
        .collect();
    cuts.sort_unstable();
    let mut out = Vec::new();
    for &MemberListRange(start, end) in a {
        let mut from = start;
        let mut done = start > end;
        for &(cut_start, cut_end) in &cuts {
            if done || cut_start > end {
                break;
            }
            if cut_end < from {
                continue;
            }
            if cut_start > from {
                out.push(MemberListRange(from, cut_start - 1));
            }
            if cut_end >= end {
                done = true;
            } else {
                from = cut_end + 1;
            }
        }
        if !done {
            out.push(MemberListRange(from, end));
        }
    }
    out
}
