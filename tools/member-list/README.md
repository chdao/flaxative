# Member list range fixtures (#195)

`range-fixtures.mjs` writes `fixtures/member_list/ranges/*.json`: the op 14 member list ranges
the fork's web client computes for a viewport, which
`crates/flaxative-core/tests/member_list_ranges.rs` (`ranges_match_the_original`,
`normalize_matches_the_original`) compares with `flaxative_core::member_list::ranges`. Run by
hand, never by CI (Node 18 or later, no packages):

    node tools/member-list/range-fixtures.mjs

The script holds copies, line for line with the TypeScript types removed, of the web client's
`normalizeMemberListRanges`, `resolveVisibleRowBounds`, `buildMemberListRangeWindow`
(`member/utils/MemberListRangeUtils.ts`), `buildMemberListLayout`, `getTotalRowsFromLayout`,
`buildMemberListRowOffsets` (`member/utils/MemberListLayout.ts`) and `findRowForOffset`
(`channel/components/pickers/shared/PickerRowLayout.ts`), at the fork's `ba98441b4`. A viewport
is given as rows; the script turns it into pixels on the original's offset table (44 px
members, 32 px headers), checks that `findRowForOffset` gives the same rows back, and runs the
original's row-offset path, composed as `commitRangeUpdate` does
(`normalize([[0, 99], ...window])`, no overscan page).

- `window_<case>.json`: `{first, last, buffer, total, ranges}`, plus `groups`, `scroll_top` and
  `client_height` for the reader. `total` is passed as it is: `null` (no list yet) and 0 both
  give `[[0, 99]]` (spec §6.2; `ChannelMembers.tsx` turns a total of 0 into "unknown").
- `normalize_<case>.json`: `{input, output}`.

Every case stays inside Flaxative's clamp of the viewport action (a buffer of at most 256 rows,
at most 700 visible rows, spec D13), so that the fixtures test the original's maths, not the
clamp. The script deletes the directory's JSON files before writing.
