# Member List Ranges Implementation Plan (#195)

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A community's member list scrolls from its first row to its last at any size. It is virtualised (44 px member slots, 32 px header slots, placeholder rows for rows not loaded), reports the visible row window, and the core turns that window into op 14 ranges as the original does (resident `[0, 99]`, 100-row pages, a buffer of half a viewport, at most 10 ranges, a 50 ms settle, rows outside the ranges pruned, a range that does not arrive recovered after 1 s, at most 3 times). `wanted_ranges` is replaced. A frame costs what the viewport holds, never what the list holds. Charles asked for it in #195 (comment of 2026-12-06).

**Architecture:**
- `flaxative-core`: `member_list` becomes a module directory. `member_list::ranges` (pure range maths, the original's `MemberListRangeUtils.ts` in rows) and `member_list::layout` (rows from groups, by binary search). `UserAction::MemberListViewport` feeds the subscription: `desired`, a 50 ms `pending`, prune on commit, filter on apply, `hydrated`, and a recovery that drops the missing ranges and asks again 1 s later. `selectors::members::member_window` returns only the rows of a range.
- `flaxative-ui`: `screens/main/member_list` becomes a module directory with a pure pixel `layout`. Community lists use 44 px and 32 px slots; a row has at most one line under the name. The view is a spacer, the rows of the render window and a spacer inside the existing `scrollable` (the emoji grid's pattern). Rows not held are placeholders (`widgets::skeleton`). The Activity section draws on rows 0–99. The window is reported to the core after each update.
- `fluxer-devserver`: a member generator, the server's subscription rules (subset → nothing), the offline threshold, opt-in coalescing, and the scenarios `member_list_large`, `member_list_offline`, `member_list_stall`.
- `apps/flaxative`: an end-to-end runtime test over those scenarios.
- `fluxer-proto`, `fluxer-api`, `fluxer-gateway`: unchanged.

**Tech Stack:** Rust (the workspace toolchain), iced 0.14, tokio, the axum devserver, `proptest` (already a workspace dev-dependency), Node only to regenerate range fixtures (`tools/member-list/`, not run by CI). **No new external dependency.** A task that finds it needs one stops and asks.

**Spec:** `docs/superpowers/specs/2026-12-06-flaxative-member-list-ranges-design.md` (cited as *spec §n*; its decisions as *D1–D14*). The original web client is `~/src/fluxer-soundboard/fluxer_app` at `ba98441b4`, read only (*original*, paths under `src/features/`); the server is `~/src/fluxer-soundboard/fluxer_gateway/src/guild/`, read only. The agent contract is `CLAUDE.md`.

## Global Constraints

- **Tracking issue: #195.** Every commit carries `Refs #195` and its task issue. Task issues: label `task`, title `Member list ranges <N>: <name>`, body linking #195 and this plan, created by the orchestrator before a wave starts. Commit trailer: `Co-Authored-By: Claude <the implementing model> <noreply@anthropic.com>`.
- **Charles is not asked.** Spec §15 lists every decision with the alternative. A task that believes a decision is wrong builds it as decided and says so in its report. A real blocker gets an issue labelled `question`.
- **The crate rules of `CLAUDE.md`.** `flaxative-core` has no I/O and no clock: time is `Effects::schedule` and `CoreEvent::Timer`; there is no timer cancel, a reducer remembers the id it waits for and ignores the others. `flaxative-ui` gains no I/O path. The core never sees a pixel; the UI never builds a range.
- **Server data never panics the client.** Group counts are added with saturation; every row index is checked against the layout; a range is built only by `ranges::window` and `ranges::normalize`; a hostile update (a count of `u64::MAX`, a range past the list, an op with 10,000 items) costs at most the rows of `desired`.
- **Nothing on Charles's desktop.** Every `cargo` command outside `cargo xtask ci` runs under `dbus-run-session` with `FLUXER_GAMES_FORBID=1 FLUXER_OVERLAY_FORBID=1 FLUXER_CAMERA_FORBID=1 FLUXER_KWIN_FORBID=1 FLUXER_NO_DESKTOP_NOTIFICATIONS=1 FLUXER_TTS_FORBID=1`. Never contact `fluxer.forked.io`. Never read the real profile, the keyring or the state directory. Tests use fixtures and the devserver only.
- **Values, verbatim from the original (spec §3.1):** member slot 44 px; header slot 32 px; render chunk 256 px; buffer `max(1, ceil(height × 0.5 / 44))` rows; page 100 rows; range span 99; highest range end 100,000; at most 10 ranges; resident `[0, 99]`; overscan 0 pages; settle 50 ms; resubscribe delay 1,000 ms; at most 3 resubscribe attempts. Placeholder (spec §3.6): circle 32 px; name bar 10 px high, 40–80 % wide; status bar 8 px high, 30–80 % wide; opacity 0.45 and 0.35 on `background_modifier_accent`.
- **Privacy:** no member name, user id or custom status in a log line or `Debug` output added by this work. Guild and channel ids are logged as today.
- **Goldens are never rendered on the host.** A UI task writes its scenes (code in `crates/flaxative-ui/tests/screenshots.rs`, the `MEMBER_LIST_RANGES_SCREENS` const and its `member_list_ranges_screens_are_in_the_suite_and_described` test in `screenshot_suite.rs`, a row each in `docs/screenshots/README.md`) and lists the new scene names in its report. It does **not** run `UPDATE_GOLDEN=1`. The main session draws the PNGs in the `fluxer-native-shots:u2204` container on lavapipe and commits them, with their copies in `docs/screenshots/`, on the task branch before review.
- **Existing goldens change in Task 6 only.** Task 6 moves every community member list (spec §5.1); its report lists the goldens it expects to change and why. In every other task `git diff --stat` over `crates/flaxative-ui/tests/golden` and `docs/screenshots` shows new files only. Task 8 in particular must leave Task 6's goldens byte-identical: the virtual view draws a list that fits its window exactly as the column did.
- **The gate, per task:** `cargo xtask ci` green locally (without `FLUXER_SCREENSHOT_TESTS`; the host has no lavapipe), plus `cargo clippy --workspace --all-targets --target x86_64-pc-windows-gnu -- -D warnings`. The main session runs the screenshot step in the container for UI tasks.
- **Resource rules for agents:** at most 4 compiling agents at once, each with `CARGO_BUILD_JOBS=6 CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0` and its own `CARGO_TARGET_DIR=~/src/fluxer-native-target/mlr-<N>`, deleted at merge. Check `free -g` (≥ 20 GB available) and `df -h /home` (≥ 300 GB free) before a wave. No binaries or large logs in `/tmp` or the scratchpad.
- **Repository and branching (D14):** the orchestrator cuts **`feat-member-list-ranges`** from `origin/settings`. Task branches `mlr-<N>-<slug>` are cut from it; worktrees `~/src/fluxer-native-wt/mlr-<N>`. Agents commit on their task branch only: no push, no merge, no PR, no CI dispatch, no issue comment. The main session reviews each branch, runs the gate, merges it into `feat-member-list-ranges` (`--no-ff`) and deletes the branch, the worktree and the target dir. `feat-member-list-ranges` is merged into `settings` only after Task 11, because Task 2 alone shows 100 rows where today shows 1,000. Never `git stash`.
- **Registries are append-only; registration files take short additions and conflicts keep both sides:** `UserAction`, `CoreEvent`, `Effect`; `lib.rs`/`mod.rs`, READMEs, `crates/flaxative-core/src/{app.rs,event.rs,machine/scope.rs}`, `crates/flaxative-ui/tests/{screenshots.rs,screenshot_suite.rs}`, `docs/screenshots/README.md`, `docs/parity/*`, `CHANGELOG.md`.
- **CHANGELOG:** Task 6 adds one line under `### Other` (rows in 44 px slots; one line under the name). Task 9 adds one line under `### Highlights` (the member list of a community of any size scrolls to its last member, #195). Other tasks add none.

## Decisions made in the plan

1. **Range maths lives in `flaxative-core`, not `fluxer-proto`.** `fluxer-proto` keeps the type and the constants it has. So there is no protocol task.
2. **Task 1 lands every cross-task interface first** (`CLAUDE.md`, "interfaces first"): the two pure modules, the read accessors on `MemberList`, and `UserAction::MemberListViewport` as an action the reducer ignores. Tasks 2 and 4 then work in different files of the same crate, and the UI tasks compile against the action.
3. **The pixel layout takes group counts, not models:** `layout::Metrics { top: f32, counts: &[u64] }`. The same functions serve the model builder, the view, the image pass and the tests.
4. **`MainModel::members` becomes an enum:** `Members::Community(MemberListModel)` or `Members::GroupDm(Vec<MemberGroupModel>)`. The group DM path keeps `MemberGroupModel`, today's `view` (renamed `column_view`) and today's goldens.
5. **`model(app)` needs the viewport.** The builder takes the list's `MemberViewport` and its `Expansion` (both from `member_list::State`) to know which rows to build. Task 8 changes the signature and every caller.
6. **The fallback list goes through the same window.** `member_window` slices the list `member_list(app, guild)` builds from the members the client has; every row is held, nothing is a placeholder.
7. **The recovery reuses `REFRESH_AFTER`** (1 s) between its two requests, and the resume refresh (#706) subscribes `desired`.
8. **Range fixtures come from the original's code.** `tools/member-list/range-fixtures.mjs` copies `normalizeMemberListRanges`, `resolveVisibleRowBounds` (the row-offset branch, fed a synthetic offset table) and `buildMemberListRangeWindow` line for line and writes JSON cases. The Rust tests read them. Node is needed only to regenerate.
9. **The devserver's coalescing is real-time and off by default** (`[member_list] coalesce_ms`), so no existing scenario or test changes. `member_list_stall` sets 400 ms, which leaves the tests wide margins on a loaded machine.
10. **Performance is pinned by counts, not by timings:** rows in the model, rows drawn, rows held. No test measures a duration.

---

## Review Focus

1. **A range the user looks at never loads.** Every path from a viewport to a hydrated window: a fast scroll over many pages, a return to a dropped page (the server's subset silence), a channel change mid-settle, a resume mid-recovery, a list that grows or shrinks under the viewport. Pinned by `a_stalled_range_is_dropped_and_asked_again`, `three_recoveries_then_quiet`, `a_channel_change_abandons_the_pending_ranges` (Tasks 2, 3) and `the_stall_scenario_recovers` (Task 10).
2. **Rows the client should not hold.** Rows outside `desired` after a merged answer, rows of the previous channel, rows past the end, a stale row left when a range is re-added. Pinned by `rows_outside_the_ranges_are_never_kept`, `prune_on_commit` and the property test `held_rows_are_inside_desired` (Task 2).
3. **A frame that grows with the list.** Any walk over all rows or all members per frame or per scroll event: in the selector, the model builder, the image pass, `clock_shown`, the hover lookups. Pinned by `window_touches_only_its_rows`, `the_model_is_bounded_by_the_viewport`, `the_view_draws_only_the_render_window` (Tasks 4, 8).
4. **Off-by-one at the edges.** Row 0, a header as the first or last visible row, the last row of the list, a page boundary (row 99/100), the list's last page, a viewport inside the Activity section, an empty list, a list without groups, row 100,000. Pinned by the fixtures and the brute-force layout tests (Tasks 1, 6).
5. **The list moves under the pointer.** The content height or a row's top changing when rows load, when the Activity section changes, or between the column and the virtual view. Pinned by `content_height_does_not_depend_on_what_is_loaded` (Task 8) and by Task 8 leaving Task 6's goldens byte-identical.

## Dependency graph and waves

```text
Task ← depends on
1 ← —        5 ← —        9 ← 8
2 ← 1        6 ← —        10 ← 3, 5, 9
3 ← 2        7 ← —        11 ← all
4 ← 1        8 ← 4, 6, 7
```

| Wave | Tasks (run in parallel) | What lands |
|---|---|---|
| w1 | 1, 5, 6, 7 | core interfaces and pure maths; the devserver; 44 px slots and the one-line rule (goldens redrawn); the placeholder widget |
| w2 | 2, 4 | the windowed subscription; the windowed selector |
| w3 | 3, 8 | the recovery; the windowed model and the virtual view |
| w4 | 9 | the window reported to the core |
| w5 | 10 | the runtime tests, end to end |
| w6 | 11 | acceptance checklist, parity, documents |

Tasks 2 and 4 are both in `flaxative-core` but in different files (`member_list/mod.rs` and `selectors/members.rs`); Tasks 6 and 7 are both in `flaxative-ui` (`screens/main/member_list/` and `widgets/skeleton.rs`). They share only registration files.

## File structure

New:
- `crates/flaxative-core/src/member_list/{mod.rs (moved from member_list.rs),ranges.rs,layout.rs}`; `crates/flaxative-core/tests/{member_list_ranges.rs,member_list_layout.rs,member_list_window.rs}`; `tools/member-list/{range-fixtures.mjs,README.md}`; `fixtures/member_list/ranges/*.json`
- `crates/fluxer-devserver/tests/member_list_ranges.rs`; `fixtures/scenarios/{member_list_large,member_list_offline,member_list_stall}.toml`
- `crates/flaxative-ui/src/screens/main/member_list/{mod.rs (moved from member_list.rs),layout.rs,windowed.rs}`; `crates/flaxative-ui/src/widgets/skeleton.rs`; `crates/flaxative-ui/tests/{member_list_slots.rs,member_list_windowed.rs,member_list_report.rs}`
- `apps/flaxative/tests/member_list_ranges_runtime.rs`
- `docs/acceptance/member-list-ranges.md`

---

### Member list ranges 1: `flaxative-core` ranges, layout and the interfaces

**Depends on:** — · **Crates:** `flaxative-core` (and `tools/`, `fixtures/`) · spec §3.2, §3.3, §6.1, §6.2, §7.1

**Files:**
- Move: `crates/flaxative-core/src/member_list.rs` → `member_list/mod.rs` (no other change in the move's commit)
- Create: `member_list/ranges.rs`, `member_list/layout.rs`, `tools/member-list/range-fixtures.mjs`, `tools/member-list/README.md`, `fixtures/member_list/ranges/*.json`, `crates/flaxative-core/tests/member_list_layout.rs`, `crates/flaxative-core/tests/member_list_ranges.rs` (the pure tests; Tasks 2 and 3 add the reducer tests)
- Modify: `member_list/mod.rs` (the `layout` field and the accessors below), `crates/flaxative-core/src/event.rs` (`UserAction::MemberListViewport`), every exhaustive match on `UserAction` (`machine/scope.rs` and what the compiler names), `README.md`

**Interfaces:**
```rust
// member_list/ranges.rs
pub const RESIDENT: MemberListRange = MemberListRange(0, 99);
pub const MAX_BUFFER_ROWS: u16 = 256;      // D13
pub const MAX_VISIBLE_SPAN: u64 = 700;     // D13
/// `normalizeMemberListRanges`: valid, sorted, merged, cut into 100-row spans, at most 10.
pub fn normalize(ranges: &[MemberListRange]) -> Vec<MemberListRange>;
/// `[RESIDENT] ++ buildMemberListRangeWindow`, normalised (spec §6.2). `total`: `None` before a list.
pub fn window(first: u64, last: u64, buffer: u16, total: Option<u64>) -> Vec<MemberListRange>;
pub fn contains(ranges: &[MemberListRange], row: u64) -> bool;
/// `a` without the ranges of `b` (both normalised, page-aligned or not).
pub fn without(a: &[MemberListRange], b: &[MemberListRange]) -> Vec<MemberListRange>;

// member_list/layout.rs
pub const MAX_ROWS: u64 = 100_001;         // D11: rows 0..=100_000
#[derive(Clone, Debug, Default, PartialEq)] pub struct Layout { .. }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowKind { Header { group: usize }, Member { group: usize, nth: u64 }, Past }
impl Layout {
    pub fn of(groups: &[MemberListGroup], member_count: u64) -> Self;   // counts of 0 take no row
    pub fn total_rows(&self) -> u64;                                    // at most MAX_ROWS
    pub fn kind(&self, row: u64) -> RowKind;                            // O(log groups)
    pub fn headers_before(&self, row: u64) -> u64;
    pub fn header_row(&self, group: usize) -> Option<u64>;
    pub fn counts(&self) -> &[u64];                                     // per group, list order
}

// member_list/mod.rs
impl MemberList {
    pub fn layout(&self) -> &Layout;                 // rebuilt in `apply`, never per frame
    pub fn row(&self, index: u64) -> Option<&MemberListRow>;
    pub fn rows_in(&self, rows: std::ops::Range<u64>) -> impl Iterator<Item = (u64, &MemberListRow)>;
}

// event.rs
UserAction::MemberListViewport { guild_id: Snowflake, channel_id: Snowflake, first: u64, last: u64, buffer: u16 }
```

- [ ] **Step 1: The fixture script.** `range-fixtures.mjs` per Decision 8. Cases: the top of a list; one page down; a window over a page boundary; the list's last page; a total of 0; no total; a buffer of 1 and of 256; a window of 9 pages and of 12 (the cut at 10); row 99,950 with a buffer past 100,000; a list of 50 rows; lists with 1, 3 and 40 groups (headers shift the rows). Each JSON: `{ "first", "last", "buffer", "total", "ranges": [[s, e], …] }`, and for `normalize`: `{ "input", "output" }` (unsorted, overlapping, touching, a span of 250, an end past 100,000, a start past 100,000, 14 pages).
- [ ] **Step 2: Failing tests.**
  - `ranges_match_the_original` and `normalize_matches_the_original`, one assertion per fixture file.
  - proptests: `window_is_always_valid_for_the_server` (at most 10 ranges, each `end − start ≤ 99`, `end ≤ 100_000`, sorted, disjoint); `resident_is_always_first`; `the_wanted_rows_are_covered` (every row of `first − buffer ..= min(last + buffer, total − 1)` is in a range, when that span is at most 900 rows); `without_then_union_is_the_original`.
  - `layout_matches_a_walk`: for generated groups (counts 0, 1, large; 0, 1 and 40 groups; no groups with a member count), `kind`, `headers_before`, `header_row` and `total_rows` equal a brute-force walk at every row up to 5,000 and at the last rows.
  - `layout_saturates_and_stops_at_100_001`: counts of `u64::MAX` neither panic nor exceed `MAX_ROWS`.
  - `the_viewport_action_changes_nothing_yet`: dispatching `MemberListViewport` on a ready app yields no effect and leaves `app` equal.
- [ ] **Step 3: Run** `cargo test -p flaxative-core --test member_list_ranges --test member_list_layout` → FAIL.
- [ ] **Step 4: Implement.** `MemberList::total_rows` and `group_of` now answer from `layout()`; `sections()` stays for its present callers.
- [ ] **Step 5: Run** the tests and the existing `tests/member_list.rs` → PASS; gate.
- [ ] **Step 6: Commit** `refactor(core): member_list as a module` then `feat(core): member list range maths and row layout`.

### Member list ranges 2: `flaxative-core` the windowed subscription

**Depends on:** 1 · **Crates:** `flaxative-core` · spec §6.1–§6.3, §5.7

**Files:**
- Modify: `crates/flaxative-core/src/member_list/mod.rs` (`Subscription` gains `viewport`, `desired`, `pending`; `MemberLists::subscribe` handles the action and the settle timer; `MemberList::apply` takes the desired ranges; `wanted_ranges` is deleted; the module documentation's "This client has no windowed list yet" paragraph is rewritten), `crates/flaxative-core/src/app.rs` (only if `subscribe`'s arguments change), `crates/flaxative-core/tests/member_list.rs` (`a_long_list_asks_for_ranges_covering_it_up_to_the_server_limit` is replaced), `README.md`
- Test: `crates/flaxative-core/tests/member_list_ranges.rs`

**Interfaces:**
- Consumes: `ranges::{window, normalize, contains, RESIDENT}`, `Layout`, `Effects::schedule`, `CoreEvent::Timer`.
- Produces:
```rust
pub const SETTLE_AFTER: Duration = Duration::from_millis(50);
impl MemberLists {
    /// The ranges wanted for the list shown in `guild` (`[[0, 99]]` without one).
    pub fn desired(&self, guild: Snowflake) -> &[MemberListRange];
}
```

- [ ] **Step 1: Failing tests** (plain asserts on the effects of `App::dispatch`; timers fired by sending `CoreEvent::Timer(id)` with the id read from `Effect::Schedule`):
  - `a_new_list_is_subscribed_at_once_with_the_resident_range` (no timer).
  - `a_viewport_inside_the_first_page_sends_nothing`.
  - `a_viewport_further_down_waits_50_ms_then_sends`: `Schedule { after: 50 ms }`, no op 14 before the timer, then `member_list_channels: {channel: [[0, 99], [1200, 1299]]}`.
  - `a_newer_viewport_replaces_the_pending_one`: the first timer firing sends nothing; the second sends the newer ranges only.
  - `back_to_the_desired_ranges_drops_the_pending_change`.
  - `prune_on_commit`: rows 1200–1299 are held; after the commit of `[[0, 99], [2000, 2099]]` only rows 0–99 are.
  - `rows_outside_the_ranges_are_never_kept`: a `SYNC` of `[500, 599]` while `desired` is `[[0, 99]]` leaves no row past 99, and the groups and counts of the update are taken.
  - `the_total_changing_recomputes_the_ranges_without_the_ui`: a viewport at the end of a 3,000-row list, then an update that makes it 1,000 rows: the ranges move to the new last page after a settle.
  - `a_channel_change_abandons_the_pending_ranges`: the old timer firing sends nothing; the new channel gets `[[0, 99]]`.
  - `closing_the_member_list_forgets_the_viewport`; `a_viewport_for_another_channel_is_ignored`.
  - `a_reconnect_sends_the_desired_ranges`; `a_resume_refresh_subscribes_the_desired_ranges` (#706 with windowed ranges).
  - `the_action_is_clamped`: `buffer: u16::MAX`, `last` below `first`, a span of a million rows: at most 10 ranges, no panic.
  - proptest `held_rows_are_inside_desired`: any sequence of viewports, timers and updates (ranges inside or outside `desired`) leaves every held row inside `desired` and inside the list.
- [ ] **Step 2: Run** → FAIL.
- [ ] **Step 3: Implement** spec §6.2 and §6.3. The existing send path (`sent != wanted`) sends `desired`; nothing else builds a request.
- [ ] **Step 4: Run** the new tests and `tests/member_list.rs`, `tests/member_row_presence.rs` → PASS; gate.
- [ ] **Step 5: Commit** `feat(core): member list ranges follow the viewport`.

### Member list ranges 3: `flaxative-core` hydration and the recovery

**Depends on:** 2 · **Crates:** `flaxative-core` · spec §3.4, §6.4, §6.5

**Files:**
- Modify: `crates/flaxative-core/src/member_list/mod.rs` (`MemberList::hydrated`, `Subscription::{stall, regain}`, the two timers), `README.md`
- Test: `crates/flaxative-core/tests/member_list_ranges.rs`

**Interfaces:**
```rust
pub const STALL_AFTER: Duration = Duration::from_secs(1);
pub const MAX_RECOVERIES: u8 = 3;
impl MemberList {
    /// Every row of `ranges` inside the list is a header row or a held row, and a payload arrived.
    pub fn hydrated(&self, ranges: &[MemberListRange]) -> bool;
    /// The ranges of `ranges` with a row that is neither.
    pub fn missing(&self, ranges: &[MemberListRange]) -> Vec<MemberListRange>;
}
```

- [ ] **Step 1: Failing tests:**
  - `hydrated_counts_headers_and_rows_past_the_end`: a range of only header rows and held rows; a range half past the end; a range wholly past the end; no payload yet → not hydrated.
  - `a_send_arms_the_stall_timer`; `an_answer_before_the_timer_settles_it` (the timer firing then sends nothing).
  - `a_stalled_range_is_dropped_and_asked_again`: `[[0, 99], [1200, 1299]]` sent, only `[0, 99]` answered; the stall timer sends `[[0, 99]]` and schedules 1 s; that timer sends `[[0, 99], [1200, 1299]]` and arms the stall timer.
  - `a_stalled_resident_range_unsubscribes_first`: nothing answered; the recovery sends `{channel: []}`, then the full ranges.
  - `three_recoveries_then_quiet`: after the third, the stall timer firing sends nothing and schedules nothing.
  - `new_ranges_reset_the_count_and_abandon_a_recovery`: a commit between the two halves; the `regain` timer firing sends nothing.
  - `an_unchanged_viewport_checks_again`: after an answer completes the ranges the count is 0; a later unchanged viewport with a missing row arms the timer once.
  - `a_disconnect_abandons_the_recovery`; `a_resume_mid_recovery_runs_the_refresh_only`.
  - `every_timer_is_told_apart`: the settle, stall, regain and refresh timers fired in every order never send a request twice (a table of orders).
- [ ] **Step 2: Run** → FAIL. **Step 3: Implement** spec §6.4. **Step 4: Run** → PASS; gate.
- [ ] **Step 5: Commit** `feat(core): recover member list ranges that do not arrive`.

### Member list ranges 4: `flaxative-core` the windowed selector

**Depends on:** 1 · **Crates:** `flaxative-core` · spec §5.5, §5.6, §9

**Files:**
- Modify: `crates/flaxative-core/src/selectors/members.rs`, `README.md`
- Test: `crates/flaxative-core/tests/member_list_window.rs`

**Interfaces:**
```rust
#[derive(Clone, Debug, PartialEq)]
pub struct MemberWindow {
    pub groups: Vec<WindowGroup>,        // every group with members, in list order
    pub total_rows: u64,
    pub first: u64,                      // the row of `rows[0]`
    pub rows: Vec<WindowRow>,            // the rows asked for that lie inside the list
}
#[derive(Clone, Debug, PartialEq)]
pub struct WindowGroup { pub kind: MemberGroupKind, pub role: Option<Role>, pub count: u64 }
#[derive(Clone, Debug, PartialEq)]
pub enum WindowRow { Header(usize), Member(Box<WindowMember>), Missing }
#[derive(Clone, Debug, PartialEq)]
pub struct WindowMember { pub member: GuildMember, pub status: UserStatus, pub lines: RowLines, pub cosmetics: Option<RowCosmetics> }

/// The rows `rows` of the list shown in `guild`: the server's list, else the list built from
/// the members the client has (every row held). `None` for an unknown or unavailable guild.
pub fn member_window(app: &App, guild: Snowflake, rows: std::ops::Range<u64>) -> Option<MemberWindow>;
/// The members of rows 0–99 whose row shows a game, in row order (the Activity section).
pub fn resident_players(app: &App, guild: Snowflake) -> Vec<WindowMember>;
/// Whether a row of 0–99 is `user`'s (for `clock_shown`).
pub fn resident_has(app: &App, guild: Snowflake, user: Snowflake) -> bool;
```
`WindowMember` is what `listed_row` and `row_cosmetics` give today for one row (#1537: the row's own presence, held to its group's side).

- [ ] **Step 1: Failing tests:**
  - `a_window_has_headers_members_and_missing_rows`: a 3,000-row list holding rows 0–99 and 1200–1299; the window 1190..1210 is 10 `Missing` then 10 members; a header row inside a window is `Header(group)` whether or not its range is held.
  - `a_window_is_cut_to_the_list`; `an_empty_range_is_empty`.
  - `window_touches_only_its_rows`: on a list of 100,000 rows with 1,000 held, `member_window(.., 50_000..50_050)` returns 50 rows; asserted through a counting wrapper on `MemberList::rows_in` in the test build, or by the function's shape in review (no call to `sections`).
  - `the_fallback_list_has_no_missing_row`: before any update, the window of the READY members.
  - `rows_keep_their_own_presence` (#1537, one row of an online group and one of "Offline").
  - `resident_players_are_those_of_rows_0_to_99`: a player at row 40 and one at row 400 (held): only the first.
  - `resident_has_is_about_the_first_hundred_rows`.
- [ ] **Step 2: Run** → FAIL. **Step 3: Implement**; `member_list` stays for the fallback and its other callers. **Step 4: Run** → PASS; gate.
- [ ] **Step 5: Commit** `feat(core): member list window selector`.

### Member list ranges 5: `fluxer-devserver` large lists and the server's rules

**Depends on:** — · **Crates:** `fluxer-devserver` (and `fixtures/`) · spec §3.7, §8

**Files:**
- Modify: `crates/fluxer-devserver/src/member_list.rs` (subscription rules, threshold, coalescing, the request log), `crates/fluxer-devserver/src/scenario.rs` (`[members.generate]`, `[member_list]`), `crates/fluxer-devserver/src/gateway.rs` (the coalescing window's flush, `:796-810`), `README.md`
- Create: `fixtures/scenarios/{member_list_large,member_list_offline,member_list_stall}.toml`, `crates/fluxer-devserver/tests/member_list_ranges.rs`

**Interfaces:**
```toml
[members.generate]            # grows a guild of READY, deterministically
guild_id = "1554245914976059392"
members = 6000                # in total, the fixture's members included
online_every = 2              # every 2nd generated member is online
status_every = 10             # of the online ones: a custom status
game_every = 25               # of the online ones: a game (needs `[activity] presence_activities`)
[[members.generate.roles]]    # generated online members given a hoisted role
role = "<a hoisted role of the guild>"
every = 40

[member_list]
coalesce_ms = 0               # 0: every request handled at once (today)
offline_threshold = 1000      # the server's OFFLINE_RENDER_THRESHOLD
```
```rust
// for tests and the runtime test: the `member_list_channels` ranges received, in order
impl Devserver { pub fn member_list_requests(&self) -> Vec<(Snowflake, Snowflake, Vec<MemberListRange>)>; }
```
If the devserver already records received gateway frames, use that instead and say so in the README.

- [ ] **Step 1: Failing tests:**
  - `generated_members_are_listed_as_the_server_lists_them`: 6,000 members; groups in hoist order then `online`; counts add up; rows sorted by display name without case, then id; the list has `Σ (count + 1)` rows.
  - `the_offline_group_is_hidden_above_the_threshold` (3,000 offline: no `offline` group, no offline row, `member_count` 6,000) and `listed_at_or_below_it` (`member_list_offline`: 900).
  - `a_subset_request_is_answered_with_nothing`; `equal_ranges_are_answered_with_nothing`; `an_extension_is_answered_with_the_difference`; `an_empty_request_unsubscribes_and_the_next_gets_everything`.
  - `ranges_are_normalised_as_the_server_does`: a span of 250 is invalid and dropped; overlapping ranges merged and cut into 100s; an end past 100,000 dropped.
  - `requests_inside_the_window_are_merged` (`coalesce_ms = 400`): `[[0,99],[2000,2099]]` then `[[0,99],[2100,2199]]` 50 ms later: the second answer carries `[2100, 2199]`; a third request `[[0,99],[2000,2099]]` after the window gets nothing; `[[0,99]]`, then, after the window, `[[0,99],[2000,2099]]` gets `[2000, 2099]`.
  - `a_union_over_ten_ranges_keeps_the_newer_request`.
  - `a_change_deep_in_the_list_reaches_only_its_subscribers`: the scenario's timeline step.
  - `existing_scenarios_are_unchanged`: `activity` and `cosmetics_large` answer a first request byte for byte as before (a snapshot taken before the change).
- [ ] **Step 2: Run** `cargo test -p fluxer-devserver --test member_list_ranges` → FAIL.
- [ ] **Step 3: Implement.** `member_list_large` extends `activity`; `member_list_stall` extends `member_list_large` with `coalesce_ms = 400`; `member_list_offline` has 1,500 members, 600 of them online (the generator's settings chosen to give that). `[cosmetics.generate]` is untouched.
- [ ] **Step 4: Run** every devserver test → PASS; gate.
- [ ] **Step 5: Commit** `feat(devserver): large member lists and the server's range rules`.

### Member list ranges 6: `flaxative-ui` rows in slots and one line under the name

**Depends on:** — · **Crates:** `flaxative-ui` · spec §5.1, §5.2, §7.2 · **the only task that changes existing goldens**

**Files:**
- Move: `crates/flaxative-ui/src/screens/main/member_list.rs` → `member_list/mod.rs` (its own commit)
- Create: `member_list/layout.rs`, `crates/flaxative-ui/tests/member_list_slots.rs`
- Modify: `member_list/mod.rs` (`view`, `member_row`, `row_height`, `visible_rows`, `list_height`, `reach`, `visible_cards`: a `ListKind { Community, GroupDm }` argument; a community list is drawn in slots without `ROW_SPACING`), the callers in `screens/main/{mod.rs,media.rs,model.rs}`, `crates/flaxative-ui/tests/member_list_*.rs` (heights), `tests/screenshots.rs`, `tests/screenshot_suite.rs`, `docs/screenshots/README.md`, `CHANGELOG.md`, `README.md`

**Interfaces:**
```rust
// member_list/layout.rs: pure, no iced widget
pub const SLOT: f32 = 44.0;            // MEMBER_LIST_ITEM_HEIGHT_PX
pub const HEADER_SLOT: f32 = 32.0;     // MEMBER_LIST_GROUP_HEADER_HEIGHT_PX
pub const RENDER_CHUNK: f32 = 256.0;   // MEMBER_LIST_SCROLL_CHUNK_PX
#[derive(Clone, Copy, Debug)]
pub struct Metrics<'a> { pub top: f32, pub bottom: f32, pub counts: &'a [u64] }  // top: list padding + Activity section
impl Metrics<'_> {
    pub fn total_rows(&self) -> u64;
    pub fn row_top(&self, row: u64) -> f32;
    pub fn row_height(&self, row: u64) -> f32;             // SLOT or HEADER_SLOT
    pub fn row_at(&self, y: f32) -> u64;                   // findRowForOffset's rule
    pub fn content_height(&self) -> f32;
    pub fn visible(&self, viewport: MemberViewport) -> (u64, u64);            // first, last
    pub fn buffer_rows(viewport: MemberViewport) -> u16;                       // max(1, ceil(h * 0.5 / 44))
    pub fn near(&self, viewport: MemberViewport) -> std::ops::Range<u64>;     // ± one screen (images)
    pub fn render(&self, viewport: MemberViewport) -> std::ops::Range<u64>;   // 256 px chunks ± one
}
```

- [ ] **Step 1: Failing tests** in `tests/member_list_slots.rs`:
  - `pixels_match_a_walk`: `row_top`, `row_at`, `content_height` against a brute-force walk for 0, 1 and 40 groups, counts of 0, a non-zero `top`; `row_at` above the rows is 0 and below them the last row; 100,000 rows.
  - `the_buffer_is_half_a_viewport`: 0 px → 1; 44 px → 1; 1,000 px → 12; 2,160 px → 25; NaN and infinity → 1.
  - `the_render_window_is_the_originals`: against values worked from `quantizeMemberListScrollSpan` (scroll 0, height 600 → the rows of 0..1,024 px; scroll 1,000, height 600 → those of 512..2,048 px).
  - `a_community_row_is_44_px_apart_and_a_header_32`: the drawn list's row tops (headless layout) equal `Metrics::row_top`.
  - `a_group_dm_list_is_unchanged`: `list_height` and `visible_rows` with `ListKind::GroupDm` equal today's values.
  - `one_line_under_the_name`: status alone → the status line; game alone → the game's line; both → the status line and the controller glyph, whose tooltip is "Playing <game>"; neither → a 40 px row. `row_height` of a community row is never above 42.
  - `images_are_still_asked_only_near_the_viewport` (the existing viewport tests, at the new heights).
- [ ] **Step 2: Run** → FAIL.
- [ ] **Step 3: Implement.** Each community row is centred in a `SLOT`-high container; the header keeps `GROUP_PADDING`. The one-line rule is drawn the way the DM row draws it (`status_popout::{row_line, dm_line}`); the 12 px glyph sits left of the crown. The Activity section and its cards are untouched; nothing separates it from the first header but the header's own padding.
- [ ] **Step 4: Scenes** `member_list_slots`, `light_member_list_slots`, `member_list_row_status_and_game`. Report every existing golden expected to change (all that show a community member list; `activity_member_list_play_time` and its twin also lose a line where a row had both).
- [ ] **Step 5: Run** the UI tests → PASS; gate. The main session redraws the goldens and checks that only the member column differs in each.
- [ ] **Step 6: Commit** `refactor(ui): member_list as a module` then `feat(ui): member rows in 44 px slots, one line under the name`.

### Member list ranges 7: `flaxative-ui` the placeholder row

**Depends on:** — · **Crates:** `flaxative-ui` · spec §3.6, §5.4

**Files:**
- Create: `crates/flaxative-ui/src/widgets/skeleton.rs`
- Modify: `widgets/mod.rs`, `theme/palette.rs` (the two skeleton colours, from `background_modifier_accent`), `tests/screenshots.rs`, `tests/screenshot_suite.rs`, `docs/screenshots/README.md`, `README.md`

**Interfaces:**
```rust
pub const NAME_BAR: f32 = 10.0;  pub const STATUS_BAR: f32 = 8.0;
pub const OPACITY: f32 = 0.45;   pub const OPACITY_MUTED: f32 = 0.35;
/// The bar widths of placeholder `row`, as fractions of the text column: 0.40..=0.80 and 0.30..=0.80.
pub fn widths(row: u64) -> (f32, f32);                 // xorshift32 seeded from the row; a seed of 0 uses 0x9e3779b9
#[derive(Clone, Copy, Debug)]
pub struct RowMetrics { pub slot: f32, pub padding_x: f32, pub avatar: f32, pub gap: f32, pub name_line: f32, pub status_line: f32, pub width: f32 }
/// A member placeholder: a circle and two bars. Not a target.
pub fn member_row<'a, M: 'a>(row: u64, metrics: RowMetrics) -> Element<'a, M>;
```

- [ ] **Step 1: Failing tests** (unit tests in the module): `widths_are_in_range_for_every_row` (0..10,000 and `u64::MAX`); `widths_are_stable` (the same row twice; five pinned values); `neighbouring_rows_differ`.
- [ ] **Step 2: Implement.** Static: no animation, no subscription (D6).
- [ ] **Step 3: Scenes** `member_list_placeholders`, `light_member_list_placeholders`: a header and eight placeholder rows in the member column, drawn with the member list's metrics passed in by the scene.
- [ ] **Step 4: Run**; gate. **Step 5: Commit** `feat(ui): skeleton placeholder for member rows`.

### Member list ranges 8: `flaxative-ui` the windowed model and the virtual view

**Depends on:** 4, 6, 7 · **Crates:** `flaxative-ui` · spec §5.3–§5.7, §7.2, §9

**Files:**
- Create: `crates/flaxative-ui/src/screens/main/member_list/windowed.rs`, `crates/flaxative-ui/tests/member_list_windowed.rs`
- Modify: `screens/main/model.rs` (`Members`, `MemberListModel`, the builder and its signature, `shown_list_has`, `:326-360, 411, 632-720`), `screens/main/member_list/mod.rs` (`view` dispatches on `Members`; today's `view` becomes `column_view` for group DMs; `activity_groups` and the card functions take the players; `in_shown_list`, `clock_shown`), `screens/main/media.rs` (every user of `model.members`: `banners_wanted` `:1438`, and the passes at `:1006, 1775-1830, 1928`), `screens/main/mod.rs` (`:2554`), every caller of the model builder, the member list tests, `tests/screenshots.rs`, `tests/screenshot_suite.rs`, `docs/screenshots/README.md`, `README.md`

**Interfaces:**
- Consumes: `selectors::members::{member_window, resident_players, resident_has}`, `layout::Metrics`, `widgets::skeleton::member_row`.
- Produces:
```rust
// model.rs
pub enum Members { Community(MemberListModel), GroupDm(Vec<MemberGroupModel>) }
pub struct MemberListModel {
    pub headers: Vec<GroupHeaderModel>,   // label, count, icon: every group
    pub counts: Vec<u64>,                 // for layout::Metrics
    pub first: u64,                       // the row of `rows[0]`
    pub rows: Vec<RowModel>,              // layout::Metrics::near(viewport), never the whole list
    pub players: Vec<MemberModel>,        // the Activity section: rows 0–99
}
pub enum RowModel { Header(usize), Member(MemberModel), Placeholder }
// member_list/windowed.rs
pub fn view<'a>(app: &App, list: &MemberListModel, media: &media::State, fonts: &LoadedFonts, state: &State, guild_id: Snowflake, channel_id: Option<Snowflake>) -> Element<'a, Message>;
```

- [ ] **Step 1: Failing tests** in `tests/member_list_windowed.rs` (lists built in the test from generated members, as `member_list_viewport.rs`'s `thousand_members`):
  - `the_model_is_bounded_by_the_viewport`: a 6,000-row list, a 1,000 px viewport anywhere: `rows.len() ≤ 3 × ceil(1000 / 32) + 2`; `headers.len()` is the group count; the builder is given a list of 100,000 rows and returns as many rows.
  - `the_view_draws_only_the_render_window`: the rows handed to the row builders are `Metrics::render(viewport)` cut to the list (counted through the pure function the view uses to pick them).
  - `content_height_does_not_depend_on_what_is_loaded`: the same list with 100, 400 and 0 held rows has the same `content_height` and the same `row_top` for every row.
  - `rows_not_held_are_placeholders_and_headers_never_are`.
  - `a_placeholder_is_not_a_target`: no hover, press or menu message from its bounds (headless).
  - `a_list_that_fits_is_drawn_as_the_column_was`: for the lists of Task 6's scenes the widget tree's row tops and heights equal Task 6's (this is what keeps its goldens byte-identical).
  - `the_activity_section_ignores_rows_past_99`; `the_activity_section_does_not_change_on_scroll` (the model at three viewports has equal `players`).
  - `images_are_asked_for_the_rows_near_the_viewport_only`: `banners_wanted` and the avatar pass on a 6,000-row list with banners; a placeholder asks for nothing.
  - `hover_and_clicks_reach_the_right_member_after_scrolling` (row 2,500).
  - `an_offset_past_a_shorter_list_counts_from_its_last_screen` (today's rule, kept).
  - `a_group_dm_list_is_unchanged`.
- [ ] **Step 2: Run** → FAIL.
- [ ] **Step 3: Implement.** The view is the emoji grid's pattern (`expressions/emoji_grid.rs:1000-1085`): the Activity section when the viewport reaches it (else its height as space), a spacer to `row_top(render.start)`, the rows, a spacer to `content_height`, inside the existing `scrollable` with the existing `on_scroll`. No `Column` over the whole list, no call to `member_list(app, guild)` or `sections()` on this path.
- [ ] **Step 4: Scenes** `member_list_large_top`, `light_member_list_large_top`, `member_list_large_scrolled`, `member_list_large_loading`, `member_list_large_boundary`, `member_list_large_end`, `member_list_large_offline` (spec §11); the scroll offset is set through the list's state, the held rows through gateway fixtures built in the test.
- [ ] **Step 5: Run** every UI test → PASS; gate. `git diff --stat` shows no existing golden changed.
- [ ] **Step 6: Commit** `feat(ui): virtual member list over a row window`.

### Member list ranges 9: `flaxative-ui` the window reported to the core

**Depends on:** 8 (and 1 for the action) · **Crates:** `flaxative-ui` · spec §5.3, §5.7

**Files:**
- Modify: `screens/main/member_list/mod.rs` (`State::reported`, `report`), the pass that runs after each update (where `media.rs:1374` asks for images), `CHANGELOG.md`, `README.md`
- Create: `crates/flaxative-ui/tests/member_list_report.rs`

**Interfaces:**
```rust
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reported { pub guild_id: Snowflake, pub channel_id: Snowflake, pub first: u64, pub last: u64, pub buffer: u16 }
impl State {
    /// The window to tell the core, if it differs from the one told last; remembers it.
    pub fn report(&mut self, list: &MemberListModel, guild_id: Snowflake, channel_id: Snowflake) -> Option<UserAction>;
}
```

- [ ] **Step 1: Failing tests:**
  - `the_first_window_is_reported_once`; `the_same_viewport_reports_nothing`.
  - `a_scroll_within_the_same_rows_reports_nothing` (2 px); `a_scroll_to_other_rows_reports_them`.
  - `a_resize_reports_the_new_buffer`.
  - `another_channel_reports_again_at_the_kept_offset` (D7).
  - `a_list_that_shrank_reports_its_last_screen`; `a_list_that_grew_reports_only_if_the_rows_changed`.
  - `the_activity_section_is_taken_off`: a viewport inside a tall Activity section reports row 0 for both; "Show all" pushing the rows down changes the report.
  - `nothing_is_reported_for_a_group_dm_or_a_closed_list`.
  - `the_report_reaches_the_core`: through the shell's update, a scroll message ends in `desired` covering the page shown (with Task 2 merged; until then the action is ignored and the test asserts the dispatched action).
- [ ] **Step 2: Run** → FAIL. **Step 3: Implement.** One action per change, sent from the post-update pass, never from `view`. **Step 4: Run** → PASS; gate.
- [ ] **Step 5: Commit** `feat(ui): report the member list's row window`.

### Member list ranges 10: `apps/flaxative` the runtime, end to end

**Depends on:** 3, 5, 9 · **Crates:** `apps/flaxative` (tests only) · spec §2, §10

**Files:**
- Create: `apps/flaxative/tests/member_list_ranges_runtime.rs` (`devserver` feature; the pattern of `member_cosmetics_acceptance.rs`)

- [ ] **Step 1: Tests** (each drives the UI's messages; none sleeps longer than it must; waits are on conditions with a 10 s limit):
  - `the_large_list_opens_with_one_range`: `member_list_large`; the devserver received `[[0, 99]]` once; the model's rows are members.
  - `scrolling_to_the_end_loads_every_page_passed`: the viewport moved in 2,000 px steps to the bottom, each step waited until the drawn rows are members; the requests are `[[0, 99], page…]`, never more than 10 ranges; the client holds at most 400 rows at any step.
  - `a_jump_to_the_middle_loads_within_a_second`.
  - `back_at_the_top_nothing_is_asked`: the first rows are members the moment the viewport is there.
  - `a_change_deep_in_the_list_shows_when_scrolled_there`: the scenario's timeline step.
  - `the_stall_scenario_recovers`: `member_list_stall`; viewport to page 20, then page 21 within the window, then page 20 again after it: its rows are placeholders, and members within 4 s; the requests show the narrowed and the full one.
  - `the_offline_scenario_scrolls_into_offline`: `member_list_offline`.
  - `another_channel_and_back_keeps_the_list_usable`.
  - `the_log_names_no_member`: the captured log of a run holds no generated display name or user id.
- [ ] **Step 2: Run** under the constraints' environment → PASS; gate.
- [ ] **Step 3: Commit** `test(app): member list ranges end to end`.

### Member list ranges 11: acceptance checklist, parity and documents

**Depends on:** all · **Crates:** docs only

**Files:**
- Create: `docs/acceptance/member-list-ranges.md` (spec §2's twelve items as Charles's steps, each with the command to run and what to look for)
- Modify: `docs/parity/dailyuse.md` (the "Member list" rows of spec §12), `docs/parity/activity.md` (`:74`: the member list follows the one-line rule again; `:145`: the Activity section draws on rows 0–99), `crates/flaxative-core/README.md` ("Member lists"), `crates/flaxative-ui/README.md`, `crates/fluxer-devserver/README.md` (the three scenarios and the two keys), `docs/superpowers/specs/2026-11-28-fluxer-native-game-icons-design.md` §7.8 (one line: "Amended 2026-12-06: see the member list ranges spec §5.2 and §5.5")

- [ ] **Step 1:** `grep -rn "first 1,000 rows\|wanted_ranges" crates docs --include=*.rs --include=*.md` returns nothing but this plan and the spec.
- [ ] **Step 2:** Walk the checklist against the runtime tests: each item names the test that covers it or says "Charles only" (items 2 and 3, the look of loading; item 11, the 2 px).
- [ ] **Step 3:** Gate (`cargo xtask parity-check` is part of it). The main session then merges `feat-member-list-ranges` into `settings`.
- [ ] **Step 4: Commit** `docs: member list ranges acceptance checklist and parity`.

---

## Self-review notes

- Spec coverage: §0/§1 → Tasks 2, 8, 9; §2 → Task 11 (and the runtime tests of Task 10); §3.1 values → Global Constraints and Tasks 1, 6, 7; §3.2/§7.1 → 1; §3.3/§6.2 → 1, 2; §3.4/§6.4 → 3; §3.5/§6.3 → 2; §3.6/§5.4 → 7, 8; §3.7/§8 → 5; §4 inventory → the Files lists; §5.1/§5.2 → 6; §5.3 → 6 (the maths), 9; §5.5 → 4, 8; §5.6 → 6, 8; §5.7 → 1, 2, 9; §6.1 → 1, 2; §6.5 → 2, 3; §7.2 → 6; §9 → 4, 8 (counts), 10; §10 → each task's tests; §11 → 6, 7, 8; §12 → 11; §13 deviations → 3 (recovery), 6 (one line), 7 (static), 8 (resident rows), 11 (parity text).
- Names used across tasks: `ranges::{normalize, window, contains, without, RESIDENT}`, `Layout`, `RowKind`, `MemberList::{layout, row, rows_in, hydrated, missing}`, `UserAction::MemberListViewport`, `MemberLists::desired`, `SETTLE_AFTER`, `STALL_AFTER`, `MAX_RECOVERIES`, `REFRESH_AFTER`, `MemberWindow`, `WindowRow`, `WindowMember`, `member_window`, `resident_players`, `resident_has`, `layout::{Metrics, SLOT, HEADER_SLOT, RENDER_CHUNK}`, `ListKind`, `Members`, `MemberListModel`, `RowModel`, `skeleton::{widths, member_row, RowMetrics}`, `State::report`, `Reported`.
- Decided here rather than in the spec: where the range maths lives (Decision 1), the model's shape (4, 5), the fixture script (8), counts instead of timings (10).
- Not in this plan, on purpose: the group DM list, the thread member list, the members page, a shimmer, update batching (spec §1).
