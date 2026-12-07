# Member list ranges acceptance (#195)

A community's member list scrolls from its first row to its last at any size (spec
`docs/superpowers/specs/2026-12-06-flaxative-member-list-ranges-design.md`, plan
`docs/superpowers/plans/2026-12-06-flaxative-member-list-ranges.md`): what the automated suite
covers, the checklist of spec §2 as Charles's steps on the devserver, the steps only his own
instance can answer, and what was built differently from the plan. Written by Member list
ranges 11. The parity rows are in `docs/parity/dailyuse.md` ("Member list") and
`docs/parity/activity.md`.

**Result: not accepted yet.** Everything below ran against the devserver only. Nothing here
ran against a live server, on a real desktop or on Windows by hand; the goldens of the new
scenes are drawn on lavapipe by the main session.

## What was tested

- **Branch:** `feat-member-list-ranges` (Tasks 1–11), cut from `settings`; it merges into
  `settings` after this task.
- **By an agent:** `cargo xtask ci` on Linux without `FLUXER_SCREENSHOT_TESTS` (fmt, clippy,
  deny, core isolation, parity, the tests) and clippy for `x86_64-pc-windows-gnu`. The
  screenshot suite runs in the `fluxer-native-shots:u2204` container (lavapipe) and in the
  Forgejo CI Linux job.
- **The devserver** (Task 5, `crates/fluxer-devserver/README.md`, "Large member lists"):
  `[members.generate]`, the server's subscription rules (nothing for equal ranges or a
  subset, else the difference), the offline threshold, `[member_list] coalesce_ms`, and the
  scenarios `member_list_large` (6,000 members, 3,007 rows: "Staff" 29, "Regulars" 990,
  "Moderators" 41, "Online" 1,943; the 2,997 offline hidden; `member5002`, row 2,684, turns
  dnd two seconds in), `member_list_offline` (1,500 members, 900 offline: "Offline" listed)
  and `member_list_stall` (`member_list_large` with a 400 ms coalescing window).

### By task

| Task | What | Tests |
| --- | --- | --- |
| 1 | Range maths (`ranges::{normalize, window, contains, without}`) checked against the original's own code; the row layout by binary search; `UserAction::MemberListViewport` | `crates/flaxative-core/tests/member_list_ranges.rs` (`ranges_match_the_original`, `normalize_matches_the_original`, the property tests), `member_list_layout.rs` (`layout_matches_a_walk`, `layout_saturates_and_stops_at_100_001`) |
| 2 | Ranges follow the viewport: `[0, 99]` at once, a 50 ms settle, prune on commit, filter on apply, reset on another list, the resume refresh | `member_list_ranges.rs` (`a_viewport_further_down_waits_50_ms_then_sends`, `prune_on_commit`, `rows_outside_the_ranges_are_never_kept`, `held_rows_are_inside_desired`, `a_channel_change_abandons_the_pending_ranges`, `a_resume_refresh_subscribes_the_desired_ranges`) |
| 3 | A range that does not arrive: dropped and asked again, 1 s apart, at most 3 times | `member_list_ranges.rs` (`a_stalled_range_is_dropped_and_asked_again`, `three_recoveries_then_quiet`, `a_resume_mid_recovery_runs_the_refresh_only`, `every_timer_is_told_apart`) |
| 4 | `member_window`, `resident_players`, `resident_has` | `crates/flaxative-core/tests/member_list_window.rs` (`window_touches_only_its_rows`, `a_window_stops_at_row_100_000`, `resident_players_are_those_of_rows_0_to_99`) |
| 5 | The devserver's generator, rules, threshold, coalescing and scenarios | `crates/fluxer-devserver/tests/member_list_ranges.rs` |
| 6 | 44 px member slots, 32 px header slots; one line under the name | `crates/flaxative-ui/tests/member_list_slots.rs` (`a_community_row_is_44_px_apart_and_a_header_32`, `one_line_under_the_name`, `hover_glyph`, `a_group_dm_list_is_unchanged`); goldens `member_list_slots`, `light_member_list_slots`, `member_list_row_status_and_game`, and every community member list golden redrawn |
| 7 | The placeholder row (`widgets::skeleton`) | goldens `member_list_placeholders`, `light_member_list_placeholders` |
| 8 | The windowed model and the virtual view | `crates/flaxative-ui/tests/member_list_windowed.rs` (`the_model_is_bounded_by_the_viewport`, `the_view_draws_only_the_render_window`, `content_height_does_not_depend_on_what_is_loaded`, `a_list_that_fits_is_drawn_as_the_column_was`, `the_activity_section_does_not_change_on_scroll`); goldens `member_list_large_top` (and Light), `member_list_large_scrolled`, `member_list_large_loading`, `member_list_large_boundary`, `member_list_large_end`, `member_list_large_offline` |
| 9 | The row window reported to the core | `crates/flaxative-ui/tests/member_list_report.rs` (`the_first_window_is_reported_once`, `a_scroll_to_other_rows_reports_them`, `another_channel_reports_again_at_the_kept_offset`, `the_report_reaches_the_core`) |
| 10 | The whole client against the devserver | `apps/flaxative/tests/member_list_ranges_runtime.rs` (`devserver` feature), the nine tests named below |

## Charles's checklist (devserver)

Run each from the repository, with a build of `feat-member-list-ranges` (or `settings` once
merged). The devserver keeps everything in a scratch directory: no settings, keyring or cache
of yours is touched. "Forked" is the community; any of its text channels will do. Each item
names the test that covers it, or says **Charles only** where only an eye can tell.

1. **Opening a large list.** `cargo run -p flaxative -- --devserver member_list_large`, open
   "Forked". Look for: the member list shows at once with "Activity", "Staff — 29" and its
   rows; the scrollbar's thumb is small from the start (the list is 3,007 rows, about
   132,000 px). Covered by `the_large_list_opens_with_one_range` (one request, `[[0, 99]]`;
   every header and count known) and the golden `member_list_large_top`; the thumb's size is
   **Charles only**.
2. **Scrolling with the wheel.** Same run; scroll down steadily to the end. Look for: member
   rows all the way down; where rows are still loading, grey placeholder rows (a circle and
   two bars) for a moment, then the members. Covered by
   `scrolling_to_the_end_loads_every_page_passed` (every page passed is asked for, requests
   led by `[0, 99]`, at most ten ranges, at most 400 rows held); how the loading looks is
   **Charles only** (goldens `member_list_large_loading`, `member_list_large_boundary`).
3. **Dragging the thumb to the middle.** Back at the top, drag the thumb to the middle and let
   go. Look for: the rows fill within about a second; a role header in the middle ("Online —
   1,943") shows its name and its full count. Covered by
   `a_jump_to_the_middle_loads_within_a_second` and the golden `member_list_large_scrolled`;
   how it looks while it fills is **Charles only**.
4. **The bottom.** Drag the thumb to the very bottom. Look for: the last member row fully
   visible, nothing drawn below it but the list's bottom padding. Covered by
   `scrolling_to_the_end_loads_every_page_passed` (the last row is shown),
   `an_offset_past_a_shorter_list_counts_from_its_last_screen` and the golden
   `member_list_large_end`.
5. **Back to the top.** Drag the thumb back to the top. Look for: the first rows at once, no
   placeholder (they never left). Covered by `back_at_the_top_nothing_is_asked`.
6. **Rows look as today.** Look at a few rows: avatar, status dot, name font, banner, tag chip,
   crown as before. A member with both a custom status and a game (the generator gives every
   tenth member a status and every twenty-fifth a game, so some have both) shows the status
   under the name and a small controller at the row's end; pointing at it says "Playing <game>". Covered by
   `one_line_under_the_name`, `hover_glyph` and the golden `member_list_row_status_and_game`.
7. **The Activity section holds still.** Note the games under "Activity"; scroll to the bottom
   and back. Look for: the same games, in the same order, before and after. Covered by
   `the_activity_section_does_not_change_on_scroll`,
   `the_activity_section_ignores_rows_past_99` and `resident_players_are_those_of_rows_0_to_99`.
8. **Another channel and back.** Scroll somewhere in the middle, open another text channel of
   "Forked", then the first one again. Look for: rows show in both; no placeholder stays for
   more than about 2 s. The list keeps its scroll position across channels (D7). Covered by
   `another_channel_and_back_keeps_the_list_usable`.
9. **A range that stalls.** `cargo run -p flaxative -- --devserver member_list_stall`, open
   "Forked". Drag the thumb quickly down, further down, and back to where it first stopped,
   all within about half a second. Look for: placeholders that fill in within about 3 s with
   no other action from you. Covered by `the_stall_scenario_recovers` (page 20, page 21, page
   20 again; the client asks without page 20, then with it; its limit is 4 s to leave room on
   a loaded machine).
10. **"Offline" listed.** `cargo run -p flaxative -- --devserver member_list_offline`, open
    "Forked", scroll to the end. Look for: "Offline — 900" is the last group, its rows faded as
    today, and it scrolls like the rest. Covered by
    `the_offline_scenario_scrolls_into_offline` and the golden `member_list_large_offline`.
11. **A small community.** `cargo run -p flaxative -- --devserver`, open "Forked". Look for:
    the list as before, except that rows are 2 px further apart (44 px slots instead of 40 px
    rows 2 px apart) and headers sit in 32 px slots. Covered by
    `a_community_row_is_44_px_apart_and_a_header_32` and the goldens `member_list_slots`,
    `light_member_list_slots`; the 2 px is **Charles only**.
12. **A group DM.** `cargo run -p flaxative -- --devserver textchat`, open the group DM
    "Weekend plans", show its member list. Look for: unchanged (its rows 2 px apart, no
    placeholders). Covered by `a_group_dm_list_is_unchanged` (`member_list_slots.rs` and
    `member_list_windowed.rs`) and the unchanged group DM goldens.

Not on the checklist, because nothing shows it: `the_log_names_no_member` checks that nothing
the client logs while a large list is opened and scrolled names a member.

## On your own instance (Charles only)

The devserver answers at once; only a real server says how often placeholders are seen
(spec §14). In the largest community you are in on your instance:

- Open its member list. The first rows and Activity show as soon as the server answers; the
  scrollbar's thumb is as small as the list is long, and does not jump as rows load.
- Scroll with the wheel at a normal pace from top to bottom. Note how long placeholders stay
  (expected: a moment, about the server's round trip) and whether any row stays a placeholder.
- Drag the thumb to the bottom: the last member is fully visible.
- Drag the thumb quickly up and down a few times, then stop. Within about 3 s every row shown
  is a member, with no other action. If rows stay placeholders for longer, note where (which
  part of the list) and whether scrolling a little fills them: that is the stall of spec §6.4,
  and the server may behave differently from what was read (spec §14).
- Switch channels and come back; close and reopen the list (Ctrl+U); let the machine sleep
  and wake it (a resume): the list is usable each time.
- A member whose status changes while shown updates in place.

## Built differently from the plan

What each task built that the plan or spec did not say, or said otherwise (from the task
commits):

- **Task 1:** `ranges::window` itself clamps the viewport (700 rows) and the buffer (256 rows),
  so the reducer clamps nothing of its own (D13, `the_action_is_clamped_by_window`).
- **Task 2:** besides the plan's tests, the long-list test of `tests/member_list.rs` now scrolls
  before asking for a second page, and the 1,000-member banner acceptance test of member
  cosmetics reports a viewport that covers ten pages.
- **Task 3:** a stall timer is armed on every send, so `a_new_session_subscribes_at_once` counts
  one 1 s timer more. After three recoveries the placeholders stay until the ranges change or
  the session comes back.
- **Task 5:** the devserver records every member list request (`DevServer::member_list_requests`)
  for the runtime tests; a change to a member hidden by the offline threshold sends nothing;
  `activity` and `cosmetics_large` still answer their first request as before (pinned by
  `existing_scenarios_are_unchanged`).
- **Task 6:** the controller glyph is 12 px, muted, left of the crown. `MainModel` carries the
  list's kind (`ListKind`), which the row functions take.
- **Task 8:** the builder is `model_with(&App, &member_list::State)`, and `model(&App)` is
  `model_with` at the first screen, rather than `model` changing its signature (Decision 5).
- **Task 9:** the window is reported from the shell's post-update pass (the image pass, from
  the model it already builds), never from a view. Task 8's large scenes and windowed tests
  held deep rows without reporting a viewport, which Task 2's filter drops: they now report
  the viewport, settle and then receive the list, as the client does.
- **Task 10:** the window is the shell without a display (`TestDaemon`), handed the runtime's
  snapshots and the list's scroll messages; `the_stall_scenario_recovers` allows 4 s where the
  checklist says about 3 s.
