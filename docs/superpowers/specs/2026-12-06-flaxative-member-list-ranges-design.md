# Flaxative — Member list ranges design (scroll-windowed member list)

Date: 2026-12-06. Status: **Built** on `feat-member-list-ranges` (plan Tasks 1–11; what
was built differently is in §16), **not accepted yet**: Charles's checklist is
`docs/acceptance/member-list-ranges.md`. Charles asked for this sub-project and was not asked
again before implementation started. Every open question has a recommended answer that the
plan builds on; they are listed in §15 so that he can overrule any of them later.
Tracking issue #195 ("Member list: scroll-windowed ranges for guilds with more than 1,000
list rows").

Decisions are marked like this:
- **[Charles]**: Charles decided it, and it is binding (the issue text and his comment of
  2026-12-06 on it).
- **[our call]**: this design chose it. Charles may overrule it; all of them are in §15.

Paths:
- "Original" means the web client at `~/src/fluxer-soundboard/fluxer_app` (`ba98441b4`, read
  only; `~/src/fluxer` `main` is at the same commit). Its paths start at `src/features/`
  unless they say otherwise. Server paths start at
  `~/src/fluxer-soundboard/fluxer_gateway/src/guild/`.
- Client paths are relative to `origin/settings` at `b32183236`.

Evidence: every claim about the original, the server or the client was read in the source at
those commits. Things nobody could verify without a running server are marked *(unverified)*
and listed again in §14.

---

## 0. Decided

Charles, in #195 and his comment of 2026-12-06 **[Charles]**:

- **A virtualised member list** with fixed-height rows (44 px members, group headers per the
  fork's CSS) and placeholder rows for rows not loaded yet. It reports the visible row window.
- **Subscription ranges follow the scroll position**, as the original's: 100-row pages, a
  buffer of rows around the viewport, the resident range `[0, 99]`, a settle before sending,
  rows outside the ranges pruned, a resend when a range does not arrive.
- **A devserver scenario** with a guild of a few thousand members, to test it end to end.

### Six findings that change the picture (read before §5)

1. **The buffer is not 12 rows; it is half a viewport.** `commitRangeUpdate` computes
   `max(1, ceil(clientHeight × 0.5 / 44))` (`channel/components/ChannelMembers.tsx:281-284`,
   `MEMBER_LIST_SUBSCRIPTION_VIEWPORT_RATIO = 0.5` in `MemberListMetrics.ts:11`). It is 12 for
   a list about 1,050 px high, which is where the "12" of the earlier analysis came from. This
   design uses the formula (§5.3).
2. **A plain resend is answered with nothing.** The server syncs only what a request adds to
   the ranges it holds for the session: a request that is a subset of them gets no answer
   (`guild_member_list_subscribe.erl:123-132`), and one equal to them is not even considered
   (`guild_member_list_subs.erl:69`). And the server can hold **more** than the client asked
   last: requests for one channel that land within 100 ms are merged into their union
   (`guild_subscription_handler.erl:20, 132-153`). So a client that scrolls away from a page
   and back can ask for rows the server believes it already has, and the original's resend
   after 1 s (`useMemberListSubscription.ts:175-205`) repeats a request the server ignores.
   The original has this gap. This design recovers by dropping the missing ranges and asking
   again (§6.4) **[our call]**.
3. **The server sends rows the client no longer wants.** After such a merge it keeps updating
   the union. The original keeps only the rows inside the ranges it requested last
   (`member/state/MemberSidebar.ts:596-760`, the `requestedRanges` loop). So must we (§6.3).
4. **Flaxative's rows are 42 px apart, not 44, and some are taller.** Today's list is a column
   of 40 px rows 2 px apart (`crates/flaxative-ui/src/screens/main/member_list.rs:96-105,
   317-366`), which is the original's layout for a group DM. The original's guild list puts
   each row in a 44 px slot and each header in a 32 px one, with no gaps
   (`ChannelMembers.module.css:57-90`, `MemberListMetrics.ts:7-9`). And a Flaxative row with
   both a custom status and a game is 56 px (`row_height`, `member_list.rs:461-472`), which
   no fixed slot of the original's holds. Both change (§5.1, §5.2).
5. **The Activity section is drawn from the rows that are loaded.** It is Flaxative's own
   (game icons spec §7.8) and sits above the groups. With windowed ranges "the rows that are
   loaded" changes with every scroll, so its cards would come and go, and its height with
   them, while the user scrolls. It must draw on rows that are always there (§5.5).
6. **The model clones every loaded member on every view.** `model::member_groups`
   (`screens/main/model.rs:684-720`) builds a `MemberModel` per loaded row, and
   `selectors::members::member_list` (`crates/flaxative-core/src/selectors/members.rs`)
   clones each `GuildMember` first. That is up to 1,000 rows per frame today. The windowed
   list builds only the rows near the viewport (§9).

## 1. Goal

In a community of any size, the member list scrolls from its first row to its last. Rows are
loaded as they come into view, as in the original:

- The list's height is that of the whole list from the first answer on (the server sends
  every group's count), so the scrollbar is true and does not jump as rows load.
- Rows near the viewport that have not arrived are drawn as placeholder rows; they become
  member rows when their range arrives.
- The client subscribes the resident range `[0, 99]` plus the 100-row pages the viewport and
  its buffer touch, at most 10 ranges, 50 ms after the scroll settles.
- Rows outside the subscribed ranges are forgotten.
- A range that does not arrive within 1 s is asked for again, at most 3 times.
- The cost of a frame depends on the viewport, never on the list's length.

### Non-goals

- **Changing the server**, or `fluxer-proto`'s wire types. `MemberListRange`,
  `MEMBER_LIST_RANGE_ROWS`, `MEMBER_LIST_MAX_RANGES` and `MEMBER_LIST_RANGE_MAX_END` exist
  (`crates/fluxer-proto/src/gateway/member_list.rs:27-33`).
- **The group DM member list.** It is short, the original does not virtualise it
  (`ChannelMembers.tsx`, `GroupDMMemberListGroup`), and it keeps today's column and today's
  40 px rows.
- **The thread member list and the members page** (`threads/members.rs`, `members_page.rs`).
- **The original's 1 s batching of list updates** (`MEMBER_LIST_UPDATE_BATCH_MS`,
  `MemberSidebar.ts:122`). Flaxative applies each update at once, as today.
- **The original's remembered skeleton** shown before the first answer
  (`SkeletonLayoutMemory`). Until the first answer the list is built from the members the
  client has, as today (`members.rs`, the fallback of `member_list`).
- **A shimmer on placeholder rows** (§5.4).
- **op 14 `members`** (per-user presence subscriptions). Not sent today, not sent after.

## 2. Acceptance

Charles's checklist is `docs/acceptance/member-list-ranges.md`, written by the last task. It
runs against the devserver (`cargo run -p flaxative -- --devserver member_list_large`), never
against a live server. In short:

1. "Forked" has 6,000 members. The member list opens at once with "Activity", the first role
   group and its rows. The scrollbar's thumb is small from the start.
2. Scrolling with the wheel shows member rows all the way down; where rows are still loading,
   grey placeholder rows (a circle and two bars) appear for a moment and then fill in.
3. Dragging the scrollbar's thumb to the middle and letting go fills the rows within about a
   second. A role header in the middle of the list shows its name and its full count.
4. At the very bottom the last member row is fully visible and nothing is drawn below it.
5. Scrolling back to the top shows the first rows at once (they never left).
6. Rows keep the look they have today: avatar, status, name font, banner, tag chip, crown. A
   member with a custom status and a game shows the status under the name and a controller
   icon at the row's end, with "Playing <game>" in its tooltip (§5.2).
7. The Activity section lists the same games before and after scrolling to the bottom and
   back (§5.5).
8. Switching to another channel of the community and back keeps the list usable: rows show,
   no placeholder stays for more than about 2 s.
9. With `--devserver member_list_stall`, dragging the thumb quickly down, further down and
   back shows placeholders that fill in within about 3 s without any other action (§6.4).
10. With `--devserver member_list_offline` (1,500 members, 900 offline), the "Offline" group
    is at the end, faded as today, and scrolls like the rest.
11. In a small community (the default `--devserver`), the list looks as before except that
    rows are 2 px further apart (§5.1).
12. A group DM's member list is unchanged.

## 3. The original, pinned down

### 3.1 Constants

| Constant | Value | Where |
|---|---|---|
| `MEMBER_LIST_ITEM_HEIGHT_PX` | 44 | `channel/components/MemberListMetrics.ts:7` |
| `MEMBER_LIST_GROUP_HEADER_HEIGHT_PX` | 32 | `:9` |
| `MEMBER_LIST_SCROLL_CHUNK_PX` | 256 | `:10` |
| `MEMBER_LIST_SUBSCRIPTION_VIEWPORT_RATIO` | 0.5 | `:11` |
| `MEMBER_LIST_RANGE_MAX_SPAN` | 99 | `packages/constants/src/GatewayConstants.ts:27` |
| `MEMBER_LIST_RANGE_PAGE_SIZE` | 100 | `:28` |
| `MEMBER_LIST_RANGE_MAX_END` | 100000 | `:26` |
| `MEMBER_LIST_RANGE_MAX_RANGES` | 10 | `member/utils/MemberListRangeUtils.ts:11` |
| `SUBSCRIPTION_OVERSCAN_PAGES` | 0 | `ChannelMembers.tsx:77` |
| `MIN_SUBSCRIPTION_BUFFER_ROWS` | 1 | `ChannelMembers.tsx:78` |
| `RESIDENT_SUBSCRIPTION_RANGE` | `[0, 99]` | `ChannelMembers.tsx:79` |
| `INITIAL_RENDER_RANGE` | `[0, 64]` | `ChannelMembers.tsx:73` |
| `MEMBER_LIST_SUBSCRIPTION_SETTLE_MS` | 50 | `member/hooks/useMemberListSubscription.ts:34` |
| `MEMBER_LIST_RESUBSCRIBE_DELAY_MS` | 1000 | `:35` |
| `MEMBER_LIST_MAX_RESUBSCRIBE_ATTEMPTS` | 3 | `:36` |

### 3.2 Rows and pixels (`member/utils/MemberListLayout.ts`)

- `buildMemberListLayout` (:17-42): groups with a count of 0 take no row. Each other group
  takes a header row and then one row per member. So group *g*'s header is at row
  `Σ (count + 1)` over the groups before it, and the list has `Σ (count + 1)` rows
  (`getTotalRowsFromLayout`, :44-49). Without groups, the list has `memberCount` rows.
- `buildMemberListRowOffsets` (:56-96): a header row is 32 px, a member row 44 px, nothing
  between them. The content is as high as the last offset.
- `findRowForOffset` (`channel/components/pickers/shared/PickerRowLayout.ts:4-23`): the row
  whose top is the last at or above a pixel; 0 for a pixel at or above the top, the last row
  for one at or past the end.
- A virtual row is an absolutely placed 44 px box with its content centred
  (`ChannelMembers.module.css:57-76`); a header row is 32 px with the header's own padding
  (`0.75rem 0.5rem 0.25rem`, :78-90).

### 3.3 The window (`member/utils/MemberListRangeUtils.ts`)

`commitRangeUpdate(scrollTop, clientHeight)` (`ChannelMembers.tsx:279-316`):

1. `bufferRows = max(1, ceil(clientHeight × 0.5 / 44))`.
2. `resolveVisibleRowBounds` (:36-48): `visibleStart` and `visibleEnd` are the rows at
   `scrollTop` and at `scrollTop + clientHeight`; `startIndex = max(0, visibleStart −
   bufferRows)`; `unclampedEnd = max(startIndex, visibleEnd + bufferRows)`.
3. `buildMemberListRangeWindow` (:131-162): `endIndex = min(unclampedEnd, totalRows − 1)` when
   the total is known; `firstPage = floor(startIndex / 100)`, `lastPage = floor(endIndex /
   100)`, both at most the list's last page; with `overscanPages = 0` nothing is added. The
   result is `[0, 99]` when `firstPage > 0`, then `[page × 100, page × 100 + 99]` for each
   page. A total of 0 gives no range.
4. The subscription is `normalize([RESIDENT] ++ window)`. `normalizeMemberListRanges`
   (:96-129) drops invalid ranges (start above 100,000; ends are cut to 100,000), sorts,
   merges ranges that touch or overlap, cuts the result into spans of 100 rows and stops at
   10 ranges (`pushMemberListRangeBySpan`, :195-202): the ranges past the tenth are dropped.
5. If the ranges differ from the last ones, `subscribe(ranges)`.

The same call also sets the **render window**: the viewport widened to 256 px chunks with one
chunk either side (`quantizeMemberListScrollSpan`, `MemberListLayout.ts:134-146`), as one
range of rows without a buffer (`buildMemberListRenderWindow`, :164-177). Only those rows are
in the DOM.

Scroll events are coalesced to one per animation frame (`ChannelMembers.tsx:317-335`). A
change of `totalRows` runs the computation again (:367-369). A change of list identity (guild
or channel) resets both windows to their initial values (:359-366).

### 3.4 The subscription (`member/hooks/useMemberListSubscription.ts`)

- `subscribe(ranges)` (:96-119): empty ranges mean `[[0, 99]]`. If the ranges equal the
  desired ones, a pending change is dropped and hydration is verified. Otherwise the ranges
  wait 50 ms (each new call restarts the wait), then become the desired ones
  (`commitDesiredRanges`, :80-94).
- On commit (`handleDesiredRanges(true)`, :247-271): the retry count goes back to 0, the
  list's requested ranges are set **and its rows pruned to them at once**
  (`updateChannelSubscriptionRangesLocally` → `pruneListStateToRanges`,
  `MemberSidebar.ts:1250-1313`), and op 14 is sent with
  `member_list_channels: {channel: ranges}` (`applyChannelSubscription`, `MemberSidebar.ts`,
  with `active: true`, and `sync: true` once per guild and session).
- **Hydrated** (`member/utils/MemberListHydration.ts:52-115`,
  `MemberSidebar.hasHydratedRanges`, `MemberSidebar.ts:1162-1168`): the list has received a
  payload, and every row of every desired range that lies inside the list is a header row or
  a row the client holds.
- `verifyHydration` (:207-221) runs after every send and whenever the hydrated state changes.
  Hydrated: the retry count is reset. Not hydrated: one timer of 1 s is armed, unless 3
  resends were already made.
- When the timer fires (`resendStaleSubscription`, :175-191): the count goes up by one and
  the same request is sent again with `forceResend` (finding 2: the server ignores it unless
  the first one was lost).
- A reconnect or a new session sends the desired ranges again (`reconcileSubscription`,
  :273-284).

### 3.5 Applying an update (`MemberSidebar.applyListUpdate`, `MemberSidebar.ts:596-778`)

- Each `SYNC` op clears the rows of its range and writes its items from the range's start; a
  group item with a count of 0 takes no row.
- The new row map holds, **for the requested ranges only**, the op's row or else the row held
  before. Rows outside the requested ranges are not kept, whatever the server sent.
- Group counts, `member_count` and `online_count` are replaced.

### 3.6 Placeholder rows (`channel/components/MemberListSkeleton.tsx`)

A row of the render window that the client does not hold is a `MemberListSkeletonRow`
(`ChannelMembers.tsx:455-469`), in the same 44 px slot:

- a 2 rem circle (:16), then, 0.625 rem to its right, two bars stacked: the name's, 0.625 rem
  high, in the 1.25 rem name line; the status's, 0.5 rem high, in the 0.875 rem status line
  (:17-19; `MemberListSkeleton.module.css:19-61`);
- the name bar is 40–80 % of the text column wide, the status bar 30–80 %, from a generator
  seeded with the row's index (:20-23, :56-65; `app/components/skeleton/SkeletonSeed.ts`:
  xorshift32), so a row keeps its widths;
- the colour is `--background-modifier-accent` at opacity 0.45, 0.35 for the status bar
  (`Skeleton.module.css:4-18, 55`), with a 3.2 s shimmer that `prefers-reduced-motion` turns
  off (:16, :38-43).

A header row is never a placeholder: its label and count come from the groups.

### 3.7 The server

- `normalize_ranges` (`guild_member_list.erl:29-55`): a range is valid when `0 ≤ start ≤ end
  ≤ 100000` and `end − start ≤ 99`; valid ranges are sorted, merged and cut into spans of 100.
- A session's ranges for a list are replaced by each request
  (`guild_member_list_subs.erl:56-70`); an empty list unsubscribes. A session holds one list
  per guild (`enforce_single_session_list`, `guild_member_list_subscribe.erl:57-70`).
- What is synced (`guild_member_list_subscribe.erl:27-45, 123-139`): nothing when the new
  ranges equal the old ones; nothing when every new range lies inside an old one; otherwise
  the new ranges minus the old ones (all of them if that is empty).
- Coalescing (`guild_subscription_handler.erl:20-21, 55-168`): the first request for a
  session and channel is handled at once when the list's engine exists, and opens a 100 ms
  window. A request arriving inside the window is merged with the buffered one: an empty one
  replaces it, and replaces an empty one; otherwise the ranges are the **union**, unless the
  union has more than 10 ranges, in which case the newer request's first 10 are kept
  (`limit_lazy_subscribe_ranges`, :156-168). The window's end subscribes the merged ranges.
- Each change to a listed member resends the ranges that hold it to the sessions subscribed
  to them (`guild_member_list_sync_batch.erl`; as `crates/flaxative-core/src/member_list.rs`
  already documents).
- The `offline` group and its members are left out when it has more than 1,000 members
  (`guild_member_list_read.erl:489-502`, `guild_member_list_offline.erl:8`). The groups the
  server sends then end with `online`, and the list's rows end there. The client follows this
  already: it lays the list out from the groups it is sent.

## 4. What Flaxative has (inventory)

| Piece | Where | State |
|---|---|---|
| Lists per guild, rows by index | `crates/flaxative-core/src/member_list.rs` (`MemberLists`, `MemberList { groups, rows: BTreeMap<u64, MemberListRow> }`) | kept |
| `total_rows`, `group_of`, `sections` | `member_list.rs:199-243` | `total_rows` kept; `sections` (collects every loaded row) leaves the view path |
| `MemberList::apply` | `member_list.rs:273-320` | every `SYNC` replaces its range; rows past the end dropped; **no filter by requested range** |
| The subscription | `MemberLists::subscribe`, `member_list.rs:415-512`: `{active, sync}` once per guild and session; `member_list_channels` when `(guild, channel, ranges)` differs from what was sent; again after a reconnect; the drop-and-resubscribe after a resume (`REFRESH_AFTER` = 1 s, #706) | kept; the ranges change |
| `wanted_ranges` | `member_list.rs:517-523`: enough ranges for the whole list, at most 10 | **replaced** |
| Timers | `Effects::schedule(after) -> TimerId`, `CoreEvent::Timer(id)` (`effect.rs:2088-2092`); no cancel: a reducer remembers the id it waits for | used as is |
| The selector | `selectors::members::member_list(app, guild) -> Vec<MemberGroup>`: every loaded row cloned; the fallback built from `record.members` until a list arrives | kept for the fallback and its callers; the view uses a windowed selector |
| The model | `screens/main/model.rs:326-360, 684-720`: `MainModel::members: Option<Vec<MemberGroupModel>>`, every loaded row | replaced for guild lists |
| The view | `screens/main/member_list.rs:317-366`: one `Column` of every row inside a `scrollable`; `on_scroll` → `Message::MemberListScrolled(MemberViewport)` kept in `member_list::State` | replaced for guild lists |
| Rows near the viewport | `visible_rows`, `reach`, `list_height`, `visible_cards` (`member_list.rs:686-768`): a walk over every row's height, used to ask for images only near the viewport (`media.rs:1438-1490, 1775-1830`) | replaced by the layout's arithmetic |
| A virtual list elsewhere | the emoji grid: a spacer, the rows in view, a spacer, inside a `scrollable` (`screens/main/expressions/emoji_grid.rs:1000-1085`) | the pattern this design follows |
| Devserver lists | `crates/fluxer-devserver/src/member_list.rs`: lays the list out as the server does; answers a request with the ranges the session did not hold; at most 10 ranges; no coalescing, no offline threshold | extended |
| A large guild | `[cosmetics.generate]` grows "Forked" to 1,000 members (`cosmetics.rs:712-760`, `fixtures/scenarios/cosmetics_large.toml`) | a generator of its own is added |
| Tests | `crates/flaxative-core/tests/member_list.rs` (16 tests; `a_long_list_asks_for_ranges_covering_it_up_to_the_server_limit` pins `wanted_ranges`), `crates/flaxative-ui/tests/member_list_*.rs` | adapted |

## 5. The design: what the user sees

### 5.1 Rows in slots, as the original's **[Charles]**

In a community's list every member row sits in a **44 px slot** and every group header in a
**32 px slot**, with nothing between slots. The row is drawn as today (40 px: the 32 px
avatar and 4 px above and below; 42 px with a line under the name) and centred in its slot.
The header keeps its padding (12 px above, 4 px below, 8 px at the sides) and its 16 px line,
which is the 32 px.

The list's own padding stays (`LIST_PADDING`: 8 px at the sides and the bottom, none at the
top). The Activity section comes first, then the slots.

This moves every row of every community's list: rows are 2 px further apart than today.
Every golden that shows a community's member list is redrawn once, in a task that changes
nothing else (plan Task 6), so that the change can be reviewed as "only the member column
moved".

The fallback list (before the first answer, or when the server never answers) uses the same
slots, so nothing moves when the answer arrives. A group DM's list keeps today's column.

### 5.2 One line under the name **[our call]**

A fixed slot cannot hold a row of three lines. In a community's list a row has at most one
line under the name, by the rule the DM list and the friends list already follow
(`status_popout::{dm_line, friend_line}`; `docs/parity/activity.md:74`; Game activity spec
§9.1):

- a custom status alone: the status line, as today;
- a game alone: the game's line (the muted controller glyph and the game's name), as today;
- both: **the custom status keeps the line**, and a 12 px muted controller glyph sits at the
  row's end, left of the crown, with the tooltip "Playing <game>".

Only the last case changes. The game is still in the Activity section (for the first rows,
§5.5) and in the member's profile.

### 5.3 The visible window

The list's scrollable reports its viewport (`offset_y`, `height`) as today. From it and the
layout (§7.1) the UI computes, whenever either changes:

- `first` and `last`: the rows at the viewport's top and bottom edge, by `findRowForOffset`'s
  rule, after taking off what precedes the rows (the list's top padding and the Activity
  section's height). A viewport wholly inside the Activity section gives row 0 for both.
- `buffer = max(1, ceil(height × 0.5 / 44))`.

It sends them to the core as `UserAction::MemberListViewport` when they differ from what it
sent last for this guild and channel (§6.1). The core never sees a pixel.

The scroll offset is kept across channels and guilds, as today (`member_list::State`,
`member_list.rs:219-236`); an offset past the end of a shorter list counts from that list's
last screen. After a change of channel the UI reports the window again, because the core's
ranges went back to `[0, 99]` (§6.2).

### 5.4 Placeholder rows

A member row near the viewport that the client does not hold is drawn as a placeholder in
the same 44 px slot (§3.6): a 32 px circle where the avatar is, then, where the name starts
(`TEXT_LEFT`), a 10 px bar centred in the 20 px name line and an 8 px bar centred in the
14 px status line. The bars are 40–80 % and 30–80 % of the text column wide, from a xorshift32
generator seeded with the row's index, so a row keeps its widths from frame to frame. The
colour is the theme's `background_modifier_accent` at opacity 0.45 (the circle and the name
bar) and 0.35 (the status bar).

- **No shimmer [our call].** A shimmer needs the list to redraw continuously while any
  placeholder is on screen. The original's own reduced-motion look is the static one.
- The widths are in the original's ranges but are not its values (its seed hashes a string
  key; ours seeds from the row index) **[our call]**.
- A placeholder is not a target: no hover, no click, no menu.
- A header row is never a placeholder.

### 5.5 The Activity section draws on the resident rows **[our call]**

The section lists the games played by the members of **rows 0–99**, the range that is always
subscribed. Its rules are otherwise unchanged (game icons spec §7.8, #1536: one card per
game, the cap of 3, "Show all (N)", "+N more", the clocks).

- At the top of the list this is what the user sees today in any list of up to 100 rows.
- Scrolling does not change the section, so the rows under it do not move.
- The resident rows are the first groups of the list (the highest hoisted roles, then the
  first of "Online"), kept current by the server at all times.

What changes: in a list longer than 100 rows, a game played only by members further down no
longer has a card. Today such a list shows the games of its first 1,000 rows.

The alternative was to draw the section from every row held (the resident range plus the
window). It was rejected: cards would appear and vanish as the user scrolls, and each change
of the section's height would move the rows under the pointer.

### 5.6 What is drawn and what is asked for

- **Drawn**: the rows of the viewport widened to 256 px chunks with one chunk either side
  (§3.3's render window), a spacer above them and one below, so that the content is as high
  as the whole list (§7.1). Nothing else of the list is in the widget tree.
- **Built**: the model holds the rows within one screen of the viewport either side, as
  `visible_rows` finds them today, because images (avatars, banners, role icons) are asked
  for there (member cosmetics spec §7). The drawn rows are a part of them.
- The Activity section is drawn when the viewport reaches it, as today.

### 5.7 Edges

- **Rows past 100,000.** No range may end past row 100,000 (§3.7), so such rows could never
  load. The list is laid out as if it ended at row 100,000 **[our call]**.
- **The list shrinks** under the viewport (members leave, a group empties): the rows held
  past the new end are dropped (as today), the UI's window is clamped to the last screen and
  reported again.
- **The list grows**: the content grows; the window is computed again and reported if it
  changed.
- **The member list is closed** or another screen covers the channel: nothing is subscribed,
  as today (`member_list.rs:484-491`).
- **A list without groups** (the server sent none): `member_count` member rows and no header,
  as `total_rows` says today.

## 6. The subscription (core)

All of it lives in `flaxative-core::member_list`. No I/O, no clock: time is
`Effects::schedule` and `CoreEvent::Timer`.

### 6.1 The action

```rust
/// The rows the member list of `channel_id` shows: the first and last row in its viewport,
/// and how many rows either side it wants loaded too.
UserAction::MemberListViewport { guild_id: Snowflake, channel_id: Snowflake, first: u64, last: u64, buffer: u16 }
```

The core clamps what it is given (`last ≥ first`, `buffer ≤ 256`, a span of at most 700
rows), so that a wrong UI can never ask for more than 10 ranges' worth. An action for a
channel other than the one whose list is shown is ignored.

### 6.2 The ranges

`ranges::window(first, last, buffer, total) -> Vec<MemberListRange>` is §3.3 steps 2–4 in
rows: the resident range, then the pages from `floor(max(0, first − buffer) / 100)` to
`floor(min(last + buffer, total − 1) / 100)`, normalised, at most 10. An unknown total
(no list yet) and a total of 0 both give `[[0, 99]]`.

The subscription's state gains:

| Field | Meaning |
|---|---|
| `viewport` | the last `MemberListViewport` for the shown list, kept so that the ranges can be computed again when the total changes without asking the UI |
| `desired` | the ranges wanted; `[[0, 99]]` until a viewport says otherwise |
| `pending` | ranges waiting to become `desired`, with the timer they wait for |
| `stall` | the timer after which `desired` should be hydrated, and how many recoveries were made |
| `regain` | the timer between the two halves of a recovery (§6.4) |

They go back to their defaults when the shown guild or channel changes, when the member list
is closed, and when the session goes down.

**Settle.** When a viewport action or a list update gives ranges other than `desired`:
`pending = (ranges, schedule(50 ms))`; a pending change is replaced, its old timer forgotten.
When they equal `desired`: `pending` is dropped and hydration is verified (§6.4). When the
timer fires: `desired = ranges`, the recovery count is 0, the list is pruned to `desired`
(§6.3), and the existing send path sends them (`sent != wanted`, `member_list.rs:499-505`).

The first subscription of a list is sent at once with `[[0, 99]]`, as today. So opening a
channel costs what it costs today, and a list of up to 100 rows never sends a second request.

### 6.3 Rows the client holds

- **Prune on commit**: when `desired` changes, rows outside it are dropped at once (§3.4).
- **Filter on apply**: `MemberList::apply` keeps, of what a `SYNC` brings, only the rows
  inside `desired` (finding 3).
- Rows past the end of the list are dropped, as today.

So the client never holds more than 1,000 rows, and in practice 100 to 400.

### 6.4 A range that does not arrive

`MemberList::hydrated(ranges)` is §3.4's rule: the list has received a payload, and every
row of `ranges` inside the list is a header row or a held row.

After each send of `desired`, `stall = schedule(1 s)`. When that timer fires:

- hydrated: the recovery count goes back to 0; nothing else;
- not hydrated, and fewer than 3 recoveries made: one **recovery**;
- otherwise nothing: the placeholders stay until the ranges change or the session
  reconnects.

A list update that completes `desired` resets the count. A viewport action that leaves the
ranges unchanged arms the timer again if it is not armed and fewer than 3 recoveries were
made (`verifyHydration`).

**A recovery drops the missing ranges and asks again [our call].** Sending the same request
again is what the original does, and the server ignores it (finding 2). Instead:

1. send `desired` without the ranges that are not hydrated (an empty list if none is left,
   which unsubscribes); `regain = schedule(REFRESH_AFTER)` (1 s);
2. when `regain` fires, send `desired`; the server now sees the missing ranges as new and
   syncs them; `stall = schedule(1 s)`.

This is the mechanism the client already uses after a resume (#706): two requests a second
apart, because the server merges requests that arrive within 100 ms and runs each op 14 in a
worker of its own (`member_list.rs:14-23`). The resident range is never dropped unless it is
itself missing.

A recovery in flight is abandoned when the ranges change, the channel changes or the session
goes down. The resume refresh (#706) is unchanged and sends `desired`, not `[[0, 99]]`, when
it subscribes again.

### 6.5 What the server may still do

- Send rows outside `desired` (after a merge): filtered (§6.3).
- Answer a request late, after the ranges changed: the rows inside the new `desired` are
  kept, the others filtered.
- Never answer: three recoveries, then placeholders (§6.4).
- Send a list with other counts while the user scrolls: the layout follows the groups of the
  latest update; the window is computed again.

Server data never panics the client: every index is checked against the layout, counts are
added with saturation, and a range is built only through `ranges::window`.

## 7. Layout

### 7.1 Rows (`flaxative-core::member_list::layout`)

`Layout` is built from the groups when an update is applied (never per frame) and kept on the
`MemberList`: for each group its header row and its count, and the total. It answers, by
binary search over the groups:

- `total_rows()`, cut to 100,001 rows (§5.7);
- `kind(row) -> Header(group) | Member { group, nth } | Past`;
- `headers_before(row)`.

A list without groups has no header and `member_count` member rows.

### 7.2 Pixels (`flaxative-ui::screens::main::member_list::layout`)

With `SLOT = 44`, `HEADER = 32` and `top = LIST_PADDING.top + activity_height`:

- `row_top(row) = top + SLOT × (row − headers_before(row)) + HEADER × headers_before(row)`;
- `content_height = row_top(total_rows) + LIST_PADDING.bottom`;
- `row_at(y)`: the row whose slot holds `y`, by binary search over the groups' tops; row 0
  above the rows, the last row below them.

No array of offsets is built (the original builds one entry per row): every answer costs
`O(log groups)`. Offsets are `f32`; at 100,000 rows the content is 4.4 million px high, where
an `f32` still tells half pixels apart.

## 8. The devserver

- **A generator of members** (`[members.generate]`): grows a guild to `members`, with
  `online_every`, hoisted roles spread so that headers fall deep in the list, a custom status
  on some and a game on some. Deterministic. `[cosmetics.generate]` is left as it is.
- **The server's subscription rules**, exactly (§3.7): normalise; replace the session's
  ranges; sync nothing for equal ranges or a subset, else the difference. Today's devserver
  compares ranges one by one, which is the same for page-aligned ranges.
- **The offline threshold**: the `offline` group and its rows are left out when it has more
  than 1,000 members.
- **Coalescing**, off by default (`[member_list] coalesce_ms = 0`, so no existing scenario
  changes): with a value, the leading request is handled at once and those arriving inside
  the window are merged as the server merges them, the union subscribed at the window's end.
- Scenarios:
  - `member_list_large`: "Forked" with 6,000 members, 3,000 online in three role groups and
    "Online"; the 3,000 offline hidden by the threshold; about 3,000 rows. A timeline step
    changes the status of a member deep in the list.
  - `member_list_offline`: 1,500 members, 600 online, 900 offline: "Offline" is listed.
  - `member_list_stall`: `member_list_large` with `coalesce_ms = 400`, so that two requests
    half a second apart or closer merge and a return to a dropped page stalls (finding 2).

## 9. Performance

The rule: **nothing done per frame or per scroll event depends on the list's length.**

| Per frame | Cost |
|---|---|
| The model | the rows within one screen either side of the viewport (about 100 at 1,440 px), each a lookup in the `BTreeMap`; the group headers (as many as hoisted roles + 2); the players among the 100 resident rows |
| The view | the rows of the render window (the viewport and at most 512 px either side), two spacers |
| Layout questions | `O(log groups)` each, no allocation |
| Images wanted | computed from the model's rows; no walk over the list |

| Per event | Cost |
|---|---|
| A scroll event | one window computation in the UI; an action only when `first`, `last` or `buffer` changed |
| A viewport action | one range computation; a timer only when the ranges changed |
| A list update | the layout rebuilt from the groups (`O(groups)`); rows written for the ops; the filter |

What goes away: the clone of every loaded `GuildMember` per frame (`sections`,
`member_list`), the `MemberModel` per loaded row, the `Column` of up to 1,000 rows and its
layout, and the walks of `visible_rows` and `list_height`.

Pinned by tests that count rather than time (§10): the model's row count for a 6,000-row
list, the widget count of the view, and a selector that is handed a list of 100,000 rows.

## 10. Testing

| Level | What |
|---|---|
| Range maths | `ranges::{normalize, window}` against fixtures written by a script that copies the original's `MemberListRangeUtils.ts` line for line (`tools/member-list/range-fixtures.mjs`, `fixtures/member_list/ranges/*.json`), and property tests: at most 10 ranges, each valid for the server, `[0, 99]` always first, every row of `first − buffer ..= last + buffer` inside the list covered |
| Layout | `kind`, `headers_before`, `row_top`, `row_at` against a brute-force walk, for lists with 0, 1 and many groups, counts of 0, and 100,000 rows |
| Core reducer | plain asserts on effects (`crates/flaxative-core/tests/member_list_ranges.rs`): the settle, the prune, the filter, the recovery and its three attempts, the reset on channel change, the resume refresh with windowed ranges; every timer by id, no clock |
| Devserver | the generator's layout; the subscription rules; the threshold; coalescing (`crates/fluxer-devserver/tests/member_list_ranges.rs`) |
| UI | model tests: the window from a viewport; the action sent once per change; placeholders where rows are missing; the one-line rule; images asked only near the viewport. Golden images (§11) |
| Runtime, end to end | `apps/flaxative/tests/member_list_ranges_runtime.rs` (`devserver` feature): `member_list_large`, the viewport driven through the UI's messages from top to bottom and back; the op 14 frames the devserver received are the expected ranges; every drawn row ends up a member row; `member_list_stall` recovers within 3 s |
| Logs | no member name or user id in a log line added by this work; the existing lines keep guild and channel ids only |

## 11. Screenshot scenes

New goldens in `crates/flaxative-ui/tests/screenshots.rs`, registered in
`screenshot_suite.rs` (a `MEMBER_LIST_RANGES_SCREENS` list), with a row each in
`docs/screenshots/README.md`, drawn on lavapipe in the `fluxer-native-shots:u2204` container
by the main session:

| Golden | Shows |
|---|---|
| `member_list_slots` | a small community's list in 44 px slots: two role groups, "Online", "Offline"; `light_` twin |
| `member_list_row_status_and_game` | a row with a custom status and a game: the status line and the controller glyph at the row's end |
| `member_list_placeholders` | placeholder rows alone under a header; `light_` twin |
| `member_list_large_top` | the 6,000-member list at the top: Activity, the first role group, the small scrollbar thumb; `light_` twin |
| `member_list_large_scrolled` | scrolled to about row 2,500, all rows loaded, a role header in the middle of the window |
| `member_list_large_loading` | the same place before its range arrived: placeholders under the loaded header |
| `member_list_large_boundary` | a page boundary: rows up to row 1,499 loaded, placeholders from row 1,500 |
| `member_list_large_end` | the last rows and the bottom padding |
| `member_list_large_offline` | the "Offline" group reached by scrolling (1,500 members), faded rows |

The lists are built in the test from generated members; no clock, no animation. The existing
goldens that show a community's member list are redrawn once by Task 6 (§5.1), and
`activity_member_list_play_time` and its twin again where a row had both lines.

## 12. Parity

Rows written by the plan's last task in `docs/parity/dailyuse.md`, under a new heading
"Member list":

| Row | Status |
|---|---|
| Rows in 44 px slots, headers in 32 px slots | done |
| The list scrolls to its last row at any size (windowed ranges, #195) | done |
| Ranges: resident `[0, 99]`, 100-row pages, half-viewport buffer, at most 10 | done |
| 50 ms settle before a range change is sent | done |
| Rows outside the ranges are forgotten | done |
| Placeholder rows for rows not loaded | done; Partial: static, no shimmer |
| Resend when a range does not arrive (1 s, 3 times) | done; deviation: drops the missing ranges and asks again (§6.4) |
| List updates batched for 1 s | not built (§1) |
| The remembered skeleton before the first answer | not built (§1) |
| "Offline" hidden above 1,000 offline members | done (server rule, followed) |

`docs/parity/activity.md:74, 145` get the one-line rule (§5.2) and the resident rows (§5.5).
`crates/flaxative-core/README.md` ("Member lists") and the module documentation of
`member_list.rs` are rewritten for the windowed ranges.

## 13. Deviations from the original (deliberate)

1. A stalled range is recovered by dropping it and asking again, not by repeating the request
   (§6.4).
2. Placeholder rows do not shimmer, and their bar widths are not the original's values
   (§5.4).
3. List updates are applied at once, not batched for 1 s.
4. Before the first answer the list shows the members the client has, not a skeleton.
5. The scroll offset is kept across channels (today's behaviour); the original starts each
   list at the top.
6. Rows are built for one screen either side of the viewport (for images); the original
   holds only its render window.
7. No per-row offset array; offsets are computed from the groups.
8. Flaxative's own, not in the original: the Activity section (now from the resident rows,
   §5.5) and the controller glyph on a row with both a status and a game (§5.2).

## 14. Risks and what could not be verified

- **The server's merge and its silence on a subset** were read, not observed. If the real
  server answers a repeated request after all, the recovery of §6.4 only costs one extra
  request. If the merge behaves otherwise, the filter (§6.3) still keeps the rows right.
- **1 s between the two halves of a recovery** is taken from #706. A recovery therefore takes
  about 2 s after the 1 s it took to notice. Stalls need two range changes within 100 ms and
  a return to a dropped page, which in practice means dragging the scrollbar's thumb back and
  forth.
- **iced's `scrollable` with content millions of pixels high** *(unverified)*: the emoji
  grid's virtual list is a few thousand px. The runtime test scrolls the 6,000-member list to
  its end; the layout test covers 100,000 rows; nothing covers a real 100,000-row list on
  screen.
- **A viewport report on first draw.** The design relies on the scrollable reporting its
  viewport when it is first drawn (`member_list.rs:219-225` says it does). Until it does, the
  window is the first screen (`FIRST_SCREEN_HEIGHT`), which is inside `[0, 99]`.
- **Redrawn goldens.** Every community member list golden moves (§5.1). A real regression in
  the same task would hide among them, which is why that task changes nothing but the slots
  and the one-line rule.
- **The Windows renderer tests** run for the nightly push only (`CLAUDE.md`); the virtual
  list is first drawn on Windows there.
- **The real server at 6,000 members** was not measured: how long a range takes to arrive
  decides how often placeholders are seen. Only Charles's instance can tell.

## 15. Decisions (recommended answers; Charles may overrule any)

Nothing here blocks the plan. Each line says what the plan builds and what the alternative
was.

- **D1 — The buffer is half a viewport of rows** (`max(1, ceil(height × 0.5 / 44))`), as the
  original, not a constant 12 (§5.3). Alternative: a constant 12.
- **D2 — Every community list uses 44 px slots**, small ones too, and the fallback list
  (§5.1). All community member list goldens are redrawn once. Alternative: keep today's
  42 px pitch as the fixed slot (no golden changes, 2 px per row off the original).
- **D3 — One line under the name; the custom status keeps it, the game becomes a glyph at
  the row's end** (§5.2). Alternatives: the game keeps the line; or a taller slot for every
  row.
- **D4 — The Activity section draws on rows 0–99** (§5.5). Alternative: on every row held,
  with cards that come and go while scrolling.
- **D5 — A stalled range is dropped and asked again**, 1 s apart, at most 3 times (§6.4).
  Alternative: the original's plain resend, which the server ignores in the case that
  actually stalls.
- **D6 — Placeholders are static**, with seeded widths in the original's ranges (§5.4).
  Alternative: the 3.2 s shimmer, with a redraw loop while placeholders show.
- **D7 — The scroll offset is kept across channels**, as today (§5.3). Alternative: back to
  the top on every channel change, as the original.
- **D8 — The group DM list is not touched** (§1). Alternative: the same slots there (the
  original uses 40 px rows there).
- **D9 — No 1 s batching of updates and no remembered skeleton** (§1).
- **D10 — Rows are built one screen either side of the viewport and drawn in the original's
  256 px render window** (§5.6).
- **D11 — The list ends at row 100,000** (§5.7).
- **D12 — The devserver models the server's coalescing behind a scenario key**, off by
  default (§8).
- **D13 — The core clamps the action** (buffer ≤ 256 rows, span ≤ 700 rows) (§6.1).
- **D14 — Work lands on an integration branch `feat-member-list-ranges`** and reaches
  `settings` only when the whole plan is green, because the core change alone (ranges follow
  a viewport nobody reports yet) would show 100 rows where today shows 1,000.

## 16. As built (2026-12-06)

Everything above was built as decided (D1–D14). Where the build differs from the text, or
says more than it:

- **The clamp of D13** is in `ranges::window` itself (700 visible rows, a buffer of 256), so
  every range the core builds is clamped, not only the action's.
- **The stall timer** is armed on every send of the desired ranges (§6.4), so a new session
  waits on one more 1 s timer than before. After three recoveries the placeholders stay until
  the ranges change or the session comes back.
- **The model builder** is `model_with(&App, &member_list::State)`; `model(&App)` is kept as
  `model_with` at the first screen (`FIRST_SCREEN_HEIGHT`) rather than taking the viewport.
- **The report** (§5.3) is sent from the shell's post-update pass, which already builds the
  model for the image requests, never from a view; it is forgotten while no community list is
  shown and when another account is shown, so a list shown again is told again.
- **The filter of §6.3 applies to the screenshot scenes too**: a scene that shows deep rows
  reports its viewport, waits out the settle and then receives the list, as the client does.
- **The devserver** records every member list request (`DevServer::member_list_requests`), and
  a change to a member hidden by the offline threshold sends nothing.
- **The controller glyph** of §5.2 is 12 px, muted, at the row's end left of the crown.
- **The runtime stall test** allows 4 s where §2 item 9 says about 3 s, to leave room on a
  loaded machine.
- **Parity:** `docs/parity/dailyuse.md`, "Member list" (the rows of §12; "not built" is
  `not planned` there, the status `parity-check` accepts), and `docs/parity/activity.md`
  (Show (10), the Activity section, the member row's game).

