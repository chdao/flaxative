# Unread counts acceptance

A community's icon in the rail shows how many messages are unread in that community ("1" to
"99", then "99+") in place of the white unread pill, on a server of Charles's fork that counts
them (spec `docs/superpowers/specs/2026-12-07-flaxative-unread-counts-design.md`, plan
`docs/superpowers/plans/2026-12-07-flaxative-unread-counts.md`; Charles, 2026-12-06: "Can we
also have a number of messages in the community area that tells us how many messages were
sent in that community since we last checked?"). The parity row is in
`docs/parity/dailyuse.md` ("Guild pill | Unread message count in place of the pill"). Written
by unread counts client Task 15.

**Result: not accepted yet.** Both halves are built and tested without the live instance.

- **Server:** fork `charles/fluxer` branch `feat-unread-counts`, head `1c8aafef2` (on `main`
  `92fbde20e`), **not merged, not deployed**. Its deploy notes are
  `.forgejo/DEPLOY-unread-counts.md` on that branch (pin api, worker and gateway; no database
  step; the off switch is the limit `feature_unread_counts`).
- **Client:** branch `feat-unread-counts` of `charles/fluxer-native` (Tasks 7–15). It merges
  into `settings` without waiting for the server: until the server is deployed, Flaxative
  shows today's pills.

## What the automated suite covers

Everything runs against checked-in fixtures and `fluxer-devserver`; no test contacts
`fluxer.forked.io`. The devserver counts from its own message store by the fork's rule, so a
scenario states messages and read markers, never a count.

- **The wire** (`fluxer-proto`, Task 7): the two read-state keys read leniently (a bad value
  is absent, over 100 is 100; `hostile_counts_read_as_absent`), identify bit 30
  (`IDENTIFY_FLAGS == 1_073_741_838`), the capability from READY, the route's request in
  batches of 100 and its answer (a bad entry dropped).
- **The call** (`fluxer-api`, Task 8) and **the runtime arm** (`apps/flaxative`, Task 13,
  `tests/unread_counts_runtime.rs`): one request, no retry of its own; a 429 carries its wait,
  a 404 or 405 is "missing", a 503 a failure; the log names counts of channels, never which.
- **The capability** (`flaxative-core`, Task 10): only a live READY grants it; kept across a
  disconnect, cleared at logout and on an instance change; per account
  (`no_unread_count_request_without_capability`).
- **The store** (Task 11): READY's counts, a live message (+1 past the horizon, never twice),
  the user's own message (read), deletes (−1; at the cap the count is dropped and asked
  again), remote and local acks, "Mark as unread" (the old count is forgotten), the route's
  answer merged by the marker rule; the property test `count_and_pill_agree` against a model
  of the server.
- **The planner and the community's number** (Task 12): only unknown unread channels that make
  the pill are asked for, one request at a time, at most 100, 2 s apart, the selected
  community first; retries after 5 s and 30 s, then stop; a 429 waits; a 404 stops for the
  session; refused channels are not asked again; "Mark as unread" waits for its ack;
  passive updates ask at most every 30 s per channel; the number is the sum over exactly the
  pill's channels, never a partial sum. Since Task 15: an answer whose horizon stops short of
  the channel's newest message (a forum or media channel) is asked for at most three times
  (`an_answer_short_of_the_newest_message_is_not_asked_for_ever`).
- **The rail** (`flaxative-ui`, Task 14, `tests/unread_count_tab.rs`): the tab's text and width,
  the left-edge rule (selected → bar, a number → the tab, else the pill), no number without
  the capability (`rail_without_the_capability_is_unchanged`), a collapsed group shows none.
  Goldens (lavapipe): `rail_unread_counts`, `light_rail_unread_counts`,
  `rail_unread_counts_voice`, `rail_unread_counts_accounts`.
- **The devserver** (Task 9, `crates/fluxer-devserver/tests/unread_counts.rs`): scenarios
  `unread_counts`, `unread_counts_upstream`, `unread_counts_passive`, `unread_counts_flaky`,
  and since Task 15 `unread_counts_accounts` (two worlds).
- **End to end** (`apps/flaxative/tests/unread_counts_acceptance.rs`, Task 15): the whole client
  in-process, reading what the rail would draw (`rail_model`):
  - `the_numbers_are_there_after_start`: 3, 42, "99+", 7 with the mention badge 2, nothing for
    the muted community (its mention badge kept), 4 for the never-read channel once the route
    answered, the plain pill for the community with a channel the server will not count and
    for Forked (an unread forum and media channel); the planner then stops asking.
  - `a_live_message_a_delete_and_a_remote_ack_move_the_number`: 3 → 4, 42 → 41, 7 → nothing,
    with no request.
  - `reading_a_channel_takes_its_messages_off`: reading one of two channels leaves the
    other's 2; reading it removes the number.
  - `mark_unread_brings_the_number_back`: "Mark as unread" on the fifth newest message: 5.
  - `mark_community_read_removes_it`.
  - `a_restart_shows_the_same_numbers` (the same files and tokens, the same server).
  - `the_route_fills_what_ready_left_out`: plain pills while the route fails twice, the
    numbers after the second retry (real time, about 35 s).
  - `a_passive_community_is_asked_again`: a community heard of only through passive updates
    gets a number, and a larger one after the 30 s refresh.
  - `upstream_server_gets_zero_unread_count_requests`: on a server without the capability,
    the whole walk (start, the timeline, reading, "Mark as unread", "Mark as read", passive
    news) sends no request to the route and shows today's pills.
  - `two_accounts_one_with_counts`: each account's communities follow their own server.
  - `the_log_names_no_channel_name_or_message`.

## Charles's checklist (once the server half is deployed)

With Flaxative built from `settings` after the merge (or `feat-unread-counts`), a second
account to write messages, and the web app for "another device". Each item names the test
that covers it offline, or "Charles only".

0. **The capability.** `curl -s https://fluxer.forked.io/.well-known/fluxer` shows
   `"unread_counts": true` under `features` (deploy notes, step 6). Charles only.
1. **Counts at start.** With Flaxative closed, the second account sends 3 messages in one
   channel of a community and 2 in another channel of it. Start Flaxative: that community's
   icon shows "5" on its left edge, where the pill was. Covered:
   `the_numbers_are_there_after_start` (READY and the route). Charles only: the real server's
   counts and timing.
2. **A live message.** A sixth message while Flaxative runs: "6" at once. Covered:
   `a_live_message_a_delete_and_a_remote_ack_move_the_number`.
3. **A delete.** The second account deletes one of the unread messages: "5". Covered: the
   same test.
4. **Reading.** Open one of the two channels: the tab shows what the other channel still
   holds (while the community is selected it shows its tall bar; select another community to
   see the tab). Read the other: the tab goes. Covered: `reading_a_channel_takes_its_messages_off`.
5. **Another device.** Read the community in the web app: the tab goes in Flaxative. Covered
   offline by the scenario's remote ack; **Charles only** with the real web app.
6. **"99+".** More than 99 unread messages show "99+". Covered:
   `the_numbers_are_there_after_start` (150 unread).
7. **Muted.** A muted channel's messages do not count. A muted community shows no tab and no
   pill, as today; a mention there keeps its red badge. Covered: the same test, and
   `after_ready_only_the_unknown_unread_channels_are_asked` and
   `the_number_is_the_sum_over_the_pills_channels` in `flaxative-core`.
8. **Mentions.** A mention shows both: the red badge (mentions) and the white tab (all unread
   messages, the mentioning ones among them). Covered: the same test ("Pings": 7 and 2).
9. **"Mark as unread" and "Mark as read".** "Mark as unread" on a message brings the tab back
   with the number of messages from that one on; the community menu's "Mark as read" removes
   it. Covered: `mark_unread_brings_the_number_back`, `mark_community_read_removes_it`.
10. **The selected community** shows its tall bar, as today, and no tab. Covered:
    `the_left_edge_rule` (`flaxative-ui`); the look on screen is Charles only.
11. **Upstream.** An account on a server without counts (or the fork before the deploy)
    shows plain pills; nothing else changes there. Covered:
    `upstream_server_gets_zero_unread_count_requests`, `two_accounts_one_with_counts`.
12. **Restart.** Restarting Flaxative shows the same numbers. Covered:
    `a_restart_shows_the_same_numbers`.

Charles only, besides the items above:

- **The look** of the tab on his screens, Dark and Light ("5", "42", "99+" next to the icon,
  the ring over the icon's edge; spec §8.1's widths were estimates until the goldens).
- **Who gets a count on the real server** (spec §6.3): a channel he may not view, one without
  Read Message History (with and without the community's message history cutoff), an
  age-restricted channel for an account that may not open them: such a community keeps the
  plain pill, never a number that tells. The real gateway's "viewable channels" and
  permissions answers were never run against an agent.
- **The timing after the deploy**: no log line carries the READY step's `count_unread`
  timing; look for the `Unread count: …` lines the deploy notes list (step 6) when counts
  seem missing or slow. READY waits for counts at most 1.5 s, the route answers within 2 s.
- **The off switch** (deploy notes, section 7): set `feature_unread_counts` to 0 for
  everyone, reconnect: plain pills, discovery `false`, and no request from Flaxative after
  its new READY (a session connected before the change gets one 404 and stops asking).
- **A community with a forum or media channel** that has unread posts keeps the plain pill
  (found by Task 15; spec §16.2). Say whether it should rather show the number of its other
  channels, leaving forum and media channels out as threads are.

## Follow-ups (plan Decision 12; to be opened as issues)

- **A setting to hide the number** (spec D10): an Appearance switch, if Charles wants one.
- **A number on the selected community** (D7): the tab over the tall bar, for the other
  channels' unread messages.
- **Threads** (D4): counted once the pill sees them; with them, forum and media channels
  (spec §16.2).
- **A server-side cache** of counts (spec §6.6), keyed by channel, marker and
  `last_message_id`, if the deploy's logs ask for one.
- **Per-connection identify flags** (D8): send bit 30 only where discovery advertises the
  feature (needs `fluxer-gateway` to take flags per connection).
