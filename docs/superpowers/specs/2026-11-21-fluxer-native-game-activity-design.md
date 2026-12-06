# Fluxer Native — Game activity and quick share design (sub-project 12)

Date: 2026-11-21 (revised the same day after the owner's decision on the carrier)
Status: written by an orchestrator sub-agent under Charles's standing instruction to keep going.
**Charles decided the carrier on 2026-11-21: "I guess add this to the server first".** The
activity is therefore a real `activities` field on presence, implemented in his server fork
(branch `feature/presence-activities`, a separate plan in that repository), and this client
is written against it. The rest is **not yet reviewed by Charles**; the choices he may want
to overrule are listed in §19, and none of them blocks the build.

**Status note, 2026-11-28:** built (sub-project 12, `docs/parity/activity.md`). Square Steam
game icons next to the activity are designed and built on top of it in
`2026-11-28-fluxer-native-game-icons-design.md` (#1502): the server half is merged into the
fork's `main` (PR 28, not deployed), the client half is on `feat-game-icons`; they amend §8 (no
game art) and §9.4 (what leaves the machine: for a Steam game, also its app id, only on a
server with the capability). Cover art stays out (#1147).

Inputs: issue #872 and its comment of 2026-11-20; #705 and the In-game overlay design (cited
as *Overlay §n*; its §7, §15 and Q12 left game detection to this document); #871 (Steam
library and game night: shelved by Charles on 2026-11-18, mentioned only in §16); the server
and original client at `~/src/fluxer-soundboard` (ba98441b4, read only); the native tree on
`origin/textchat` (2a0ecbdd6); platform documentation read on 2026-11-21 (§20).

**The server branch is committed and was read by the plan's Task 1** (2026-11-21, read only,
commit `217c77735` of `feature/presence-activities`; *spikes §1* in
`docs/superpowers/research/2026-11-21-activity-spikes.md`). It confirmed the shape of §5.1 and
differed in four rules, all in the client's favour: `started_at` is optional, a refused value
clears instead of keeping the old one, the time window is 24 hours ahead (clamped) to 365 days
back, and the capability flag exists in discovery **and** READY. §5.1 and §5.5 now say what
the branch does; where an earlier passage (§4.2, §5.2, §5.3) still says "seen in progress",
"to confirm" or describes the guessed rule, §5.5 and *spikes §1* win. **The owner merged the
branch** into his fork's `main` as `a654f1286` (a rebase of `217c77735` with the same patch);
the plan's Task 19 re-checked every detail there and found no change (*spikes §1.5*). What is
left on the server side is the deploy (§15.2, step 3).

**There is no parity reference.** The original client has no game activity: no `activities`
anywhere, no game scanner. (Its Electron shell does scan the process list, but only for OBS
and XSplit, to switch streamer mode on: `fluxer_desktop/src/main/StreamerModeProcessDetection.ts`.)
This is a Flaxative addition; where other specs say "as the original", this one says what was
chosen and why.

Evidence marks used below: **source** = read in the server, original client or native tree;
**doc** = read in a primary platform document on 2026-11-21; **secondary** = third-party
code, bug trackers or forum posts only; **to confirm** = a detail of the server branch, §5.5; **seen in progress** = read in that
branch's uncommitted work on 2026-11-21;
*(unverified)* = none of these, repeated in §17.
Nothing here was observed on a machine: no process list, window list, Steam installation or
registry of Charles's was read to write this, and no agent may read one to build it (§14).

## 1. Goal

When a Flaxative user runs a game, the client notices, shows "Playing <game>" with the time
played to the other Flaxative users on the instance, and — when the user is in a voice
channel — offers one action that streams that game with the gaming preset and the game's own
sound. Windows 10/11 and Linux (KDE Plasma on Wayland first; X11; other Wayland desktops as
far as they go). Off until the user turns it on. It never touches the game's process.

Built here, in priority order:

1. **Detection**: which game is running, from process facts only — no focus information,
   because Charles's desktop cannot give any (§6).
2. **The activity**: carried in the presence's `activities` field of the upgraded server
   (§4, §5), shown in member lists, DM and friend lists, profiles and voice rows, next to a
   custom status and with a live time. Seen by Flaxative users; **web, Electron and Android
   users see nothing until the web client is taught the field** (out of scope here, §16).
3. **Privacy**: off by default, a per-game "don't show", only a display name and a start
   time ever leave the machine (§9).
   *Amended 2026-11-28:* for Steam games on a server that advertises `game_icons`, the Steam
   app id is sent too; Charles agreed ("yes"). See
   `2026-11-28-fluxer-native-game-icons-design.md` §5.4.
4. **Quick share**: "Stream <game>" in the voice panel, the call view, the tray and as a
   global shortcut (§10).
5. **Overlay tie-in**: the overlay's "When" gains "Only while a game is running" (§11).

### Non-goals

- **Anything in or against the game's process**: no injection, no hooks, no memory reads, no
  handle with more than limited-query access (§12). A hard rule, not a deferral.
- **The server change itself.** It is built in the server fork by its own plan; this
  document says what the client assumes of it (§4, §5, §15) and never modifies that tree.
- **The web client** drawing activities (§16).
- **A fallback carrier for servers without the field.** The custom-status carrier this
  document first recommended is not built (§5.3); its analysis is kept as Appendix A.
- **Steam Web API, account linking, libraries, game night** (#871; shelved).
- **Rich presence** (a game telling the client its state: map, score, party) and a Discord
  RPC socket.
- **Game art** downloaded from anywhere (§8).
  *Amended 2026-11-28:* Charles asked for square game icons in the activity bar; they are
  designed in `2026-11-28-fluxer-native-game-icons-design.md` (the server fetches Steam's icon
  and serves it from the instance's media host; no viewer contacts a third party). Cover art
  stays a non-goal.
- **Focus-based rules** ("the game I am looking at"): impossible on KDE Wayland and GNOME (§6).
- **Auto-starting a stream.** Quick share always needs the user's action.
- macOS; Steam Deck Game Mode as a tested target (§6.4).

## 2. Acceptance

Charles's checklist (`docs/acceptance/activity.md`, written by the last task; §14 lists what
only he can check). Items marked **[server]** need his instance upgraded to the server
branch (§15.2); the others can be checked against any server. In short:

1. Settings → Privacy & safety → Game activity is off after the update; nothing is scanned
   while it is off (`game_probe --watch` aside, the client's log shows no scan).
2. With it on, starting a Steam game (a native one and a Proton one on KDE; one on Windows)
   shows the game under his name in his own user area within about 5 seconds; **[server]**
   and "Playing <name>" to a second account running Flaxative, in the member list, the DM
   list, the friends list, the profile popout and the voice channel's rows.
3. **[server]** The second account's profile popout shows the time played as a running
   counter that agrees with his own to within a few seconds; quitting the game removes the
   activity everywhere within about 10 seconds.
4. **[server]** A custom status he set by hand and the game are both shown (§9.1), and the
   custom status is untouched after the game. Invisible status shows no activity to anyone.
   Another device of his (the web client open on the same account) does not remove it.
5. "Don't show <game>" from his own activity line hides that game for good, at once; a
   program that was not detected can be added by hand under a name he chooses.
6. In a voice channel with the game running: "Stream <game>" starts a stream of the game
   with its sound in one click on Windows and X11; on KDE Wayland it opens the system's
   source dialog in one click and, once he picks the game there, streams it with the game's
   sound only.
7. The overlay set to "Only while a game is running" appears when the game starts and goes
   when it ends.
8. **[server]** Killing the client while a game runs leaves no "Playing …" behind once the
   server has dropped the session (seconds; he writes down the time).
9. Against a server **without** the field (the devserver's `activity_unsupported` scenario,
   or his instance before the upgrade): detection, the own line, quick share and the overlay
   rule work; the settings say "This server does not support game activity"; nothing about
   the game is sent.

## 3. What is built (inventory)

No original to inventory. The parity task copies these rows into `docs/parity/activity.md`.

| # | Area | Item | Where |
|---|---|---|---|
| 1 | Detect | Steam games on Linux: native, Proton, Flatpak Steam | §6.2 |
| 2 | Detect | Steam games on Windows | §6.1 |
| 3 | Detect | Games the user added by hand (any launcher, any platform) | §7 |
| 4 | Detect | "Not available here" with the reason (sandboxed client, `/proc` hidden) | §6.5 |
| 5 | Name | From Steam's local manifest; from the user for added games | §8 |
| 6 | Carry | Own activity in `activities` of Identify's presence and of gateway op 3; name and start time only | §5.1, §5.2 |
| 7 | Carry | Other users' activities read from every presence object, leniently | §5.1 |
| 8 | Carry | Servers without the capability: nothing sent, said in the settings | §5.3 |
| 9 | Show | Own activity line with live time, and its menu | §9.3 |
| 10 | Show | Others' activity in the member list, DM list, friends list (one line: §9.1), profile popout and modal (card with a live time) | §9.1 |
| 11 | Show | Others' activity in sidebar voice rows and call tiles | §9.1 |
| 12 | Privacy | Master switch (off), "Show to others" switch, per-game hide list | §9 |
| 13 | Privacy | Never while invisible; a hidden game is cleared at once | §5.2, §9 |
| 14 | Privacy | No game, process or path names in logs | §9.4 |
| 15 | Share | "Stream <game>" in the voice panel and the call view | §10 |
| 16 | Share | The same in the tray menu and as a global shortcut | §10 |
| 17 | Share | Gaming preset and the game's own audio for that stream | §10 |
| 18 | Share | Window chosen without the picker on Windows and X11 | §10 |
| 19 | Overlay | "Only while a game is running" | §11 |
| 20 | Settings | Privacy & safety → Game activity; "Add a game"; one-time notice | §9.2 |
| 21 | Tools | `game_probe` for Charles; `--no-games`; a line in `--debug-info`; `FLUXER_GAMES_FORBID` | §13, §14 |

## 4. What the protocol carries

### 4.1 Today (the unmodified server; source)

**The Fluxer protocol has no activities.** Read in the gateway (Erlang), the API and the web
client at ba98441b4:

- A presence is exactly `{ user, status, mobile, afk, custom_status, guild_id? }`
  (`fluxer_gateway/src/presence/presence_payload.erl`, `build/5`). There is no `activities`,
  `game`, `since` or rich-presence field on the server at all. The only occurrence of the
  word in a client is a constant `activities: []` in the Electron shell's invisible presence
  (`fluxer_desktop/src/engine/GatewayClient.ts:55`), which the gateway ignores.
- The client's presence command (op 3, and `presence` in Identify) accepts `status`, `afk`,
  `mobile`, `custom_status`; **every other key is ignored**
  (`gateway/gateway_handler_dispatch.erl`, `parse_presence_status`). So a client that sends
  `activities` to an unmodified gateway does no harm and achieves nothing.
- `status`, `afk` and `mobile` are held **per session** in the presence process's session
  map; the custom status is one slot per user (Appendix A has its full behaviour, which the
  design no longer leans on).
- **Who receives a presence**: friends, group-DM recipients, and the guild members a client
  asked for (member list subscriptions), as `PRESENCE_UPDATE`, in READY, and in member-list
  rows. Offline and invisible users show as offline with no custom status, as do
  profile-restricted accounts.
- **Lifetime**: a lost connection shows offline after 5 seconds.
- **Limits**: op 3 is limited to 5 per connection per rolling 20 seconds; excess commands are
  dropped silently (`fluxer_docs/.../limits-and-rate-limits.md`).
- **Discovery**: `GET /api/.well-known/fluxer` carries a `features` object
  (`presigned_attachment_uploads`, `self_hosted`, …) that clients already read.
- **Where the original shows a custom status**: member list, DM list, friends list, profile
  popout and modal, the own user area. Not in voice rows.

### 4.2 With the server branch (to confirm, §5.5)

The fork's branch `feature/presence-activities` adds, starting from this document's earlier
proposal (now §15.1):

- `activities` on the client's presence (Identify and op 3): at most one entry
  `{ type: 0, name, started_at }`, held **per session**, never saved; key omitted keeps,
  `[]` or `null` clears. Seen in progress: `started_at` is an **integer of Unix
  milliseconds** and is **required**; the shape is checked in the gateway and the name and
  the time window by an API request (`validate_activities`), as for a custom status.
- `activities` in **every presence object** the gateway publishes; empty for users who show
  as offline or invisible.
- a **capability flag** by which the instance says it has the field.

### 4.3 What Flaxative has (source)

`fluxer-proto`: `Presence { guild_id, user, status, afk, mobile, custom_status }` (unknown
members are dropped on reading), `PresenceUpdate { status, afk, mobile, custom_status }`
(`custom_status` always written, `null` when none), `WellKnown { features: Value, … }`.
`fluxer-core::presence`: `by_user`, `custom_by_user`, `OwnPresence`, and `frame()` building
the op 3 that is sent whenever the frame differs from the last one sent; `session` reads
`features.presigned_attachment_uploads` at discovery, which runs at login and at start.
`fluxer-ui`: custom status in the member list, DM rows, friends, profile popout and modal
and the user area through `status_popout::line`; sidebar voice rows and call tiles show
none. `fluxer-devserver`: one presence per user (`presence.rs`: `op3`, `identify`,
`settings_changed`, `publish`). No crate has games, process scanning or foreground-window
detection.

## 5. The carrier: `activities` in presence

Decided by the owner (2026-11-21). What it means against the first draft's recommendation:

| | `activities` in presence (**built**) | custom status through op 3 (Appendix A; not built) |
|---|---|---|
| Server | the fork's branch: a release and a deploy | unmodified |
| Seen by | clients that know the field: Flaxative now, the web client when it is changed | every client |
| Time played | exact start time; every viewer counts live | in the text, in 5-minute steps |
| Next to a hand-set custom status | both | one of the two |
| Several devices | per session: no conflict | another session overwrites it until the next rewrite |
| After a crash | gone with the session | gone when a 15-minute expiry passes |
| Client machinery | one field in the frame, sent when it changes | 5-minute keep-alive, expiry, repair after overwrite |

### 5.1 The wire format the client is written against

**Client → server**, in Identify's `presence` and in op 3, beside `status`, `afk`, `mobile`
and `custom_status`:

```json
"activities": [ { "type": 0, "name": "Example Quest", "started_at": 1795285800000 } ]
```

(Confirmed at `217c77735` of the server branch and again at the merged commit `a654f1286`,
*spikes §1* and §1.5; fixtures in `fixtures/gateway/`, hand-written and checked member by
member against the merged source.)

- At most **one** entry. `type` 0 is "playing"; the client sends no other type. (The server
  treats more than one entry as invalid, which clears; an entry of another non-negative
  integer type is dropped.)
- `name`: after the server's normalisation (U+202E and form feeds removed, then trimmed),
  **1–128 UTF-16 code units**; moderated like a custom status text, and refused for a
  limited account. The client removes the same characters, trims, and shortens the name with
  an ellipsis to at most 128 UTF-16 code units, cut on a character boundary.
- `started_at`: Unix time in **milliseconds, an integer**, cut to whole seconds by the
  client, and **optional**: left out when the user switched "Show how long I've been
  playing" off, and when the game has been running for more than **364 days** (the server
  refuses a start more than 365 days old). The server sets a start up to 24 hours ahead of
  its clock to its now and refuses one further ahead.
- Key **omitted**: the session's activities are kept. `[]` or `null`: cleared. Flaxative
  writes `[]`, never `null`.
- **A refused value clears** the session's activities (a wrong shape, a refused name, a time
  out of range, a limited account); the rest of the op 3 still applies and the client is not
  told. Sending the same value again does nothing.

**Server → client**, in every presence object (`PRESENCE_UPDATE`, `PRESENCE_UPDATE_BULK`,
the `presences` of READY and `GUILD_CREATE`, member-list rows): `activities`, an array of at
most one entry `{ type, name, started_at? }` (`started_at` absent when the sender shared no
time; the name as the server normalised it), `[]` when the user shows as offline or
invisible or is profile-restricted. The key is missing from the member-list row of a member
whose presence the guild does not hold (an offline row), and from every presence of a server
without the capability: both read as none. When a user has several sessions the server
shows the activities of the session that set its activities most recently, among those whose
own status is online, idle or do not disturb; the client shows what it is given. A user
does not receive his own presence.

**Reading is lenient** (server data never panics the client, and a newer server must not
break an older client): a missing key, `null` or anything that is not an array reads as no
activities; an entry that is not an object, has no usable `name`, or has a `type` other
than 0 is **skipped**; unknown members of an entry are **ignored**; an unreadable
`started_at` reads as "no time" (an integer is Unix milliseconds; a string is tried as
ISO 8601, for robustness); the name is trimmed and cut to 128 UTF-16 code units; the first
entry that survives is the user's activity and the rest are dropped. A `started_at` in the
viewer's future counts as "now" (clocks differ).

**The capability**, published in two places: `features.presence_activities: true` in the
discovery document (`GET /api/.well-known/fluxer`), and `"presence_activities"` in READY's
new `gateway_features` array. The client reads the first where `presigned_attachment_uploads`
is read, so that Identify's presence already carries the key on an upgraded instance, and
replaces it on every READY by the second (a READY without the list: not supported). Absent,
`false` or not a boolean: not supported. `frame()` adds the key exactly when the flag is
known to be true, and the store sends a frame whenever it changes, so a flag that READY
changes causes at most one op 3 after READY; an upgrade or rollback of the server is
noticed at the next connection.

### 5.2 What the client sends, and when

`presence::frame()` gains one member. With `supported` = the capability flag:

| State | `activities` in the frame |
|---|---|
| server not supported | **key absent** — the frame is byte for byte today's |
| supported; settings not loaded yet (the existing "invisible until loaded" frame) | `[]` |
| supported; nothing to show (detection off, sharing off, no game, the game hidden, status invisible) | `[]` |
| supported; a game to show | `[ { type: 0, name, started_at? } ]` |

- **No periodic timer.** The start time is fixed when the game is first seen (§6.0), so the frame
  changes only when the game appears, ends, is replaced by another, is hidden or shown, when
  sharing or "show how long" is switched, or when the status becomes or stops being
  invisible. There is no keep-alive, no expiry and nothing to repair: the server holds the
  value for the session and drops it with the session.
- **Connect**: Identify's presence is the same frame, so a new session states its
  activities explicitly (`[]` or the game) and nothing stale survives a reconnect. A
  resumed session is assumed to keep what it had (§5.5 W8); the store's "send when the frame
  differs from the last sent" covers the rest.
- **Pacing** (the op 3 budget is 5 per 20 seconds and excess is dropped silently, which
  must never leave a hidden game showing): a frame that **removes** the activity is sent at
  once, always. A frame that **shows or changes** one is sent no sooner than 15 seconds
  after the previous frame that showed or changed one; until then the frame carries what was
  last sent if that is still to be shown and `[]` if it is not, and the newer value goes out
  when the 15 seconds have passed (one one-shot timer), if it is still wanted. Worst case two "show" and two "clear"
  frames per 20 seconds, leaving room for an idle or status change. Detection can change its
  answer every 5 to 10 seconds (§6.0, #1549), so the rule spaces a game started and quit in
  quick succession as well as a user toggling switches.
- **One game replacing another** is a clear (at once) followed by the paced show of the
  new game, because the server keeps the old value when it rejects a new one (seen in
  progress, §5.5 W3) and tells nobody: a refused name must never leave the previous game
  displayed. If the merged server clears on rejection instead, it becomes one frame.
- **Do not disturb** broadcasts like online. **Idle and away** do not remove the activity
  (§6.0: a running game counts as played).
- **Moderation**: the server tells nobody when it refuses a name. A game whose name the
  instance's filter refuses is not shown to others; the client cannot know, and its own line
  will say it is shown. Known and accepted (§17).
- The **custom status is not involved**: no frame of this feature touches `custom_status`,
  and nothing is written to the account's settings.

### 5.3 Servers without the capability

An unmodified Fluxer server, or the owner's instance before its upgrade.

**Built: the simplest honest behaviour.**

- **Nothing about the game is sent**: no `activities` key (the frame is today's), and
  nothing in the custom status.
- **Detection still works for the user's own benefit** when he switched it on: the own
  activity line, quick share (§10) and the overlay's "Only while a game is running" (§11)
  are local and need no server.
- **The settings say so**: under "Show what I'm playing to others", which is disabled:
  "This server does not support game activity. Games are still detected for the stream
  button and the overlay." The own line says "Only you can see this — this server does not
  support game activity".
- **Others' activities**: none arrive, so none are drawn.
- **The one-time notice** ("New: show the game you're playing") is shown only on an
  instance that has the capability; elsewhere it waits, unseen, for one that does.
- The capability is read at discovery — at login and at start. A server upgraded or rolled
  back **while the client runs** is noticed at the next start. After an upgrade that means
  "not shown until restart" (and the nightly that brings the feature is installed after the
  server, §15.2); after a rollback the client sends a key the old gateway ignores, and its
  own line is wrong until restart. Accepted; a flag in READY would remove it (§5.5 W1).

**Not built: the custom-status carrier as a fallback.** It was this document's first
recommendation and works against any server, so its analysis is kept (Appendix A). It is
left out of v1 because: it is a second carrier with its own timer, expiry and repair rules
and its own tests, for the instances the owner does not run; viewers would need a second
decoder, and a user with both would have to be shown once, not twice; it writes into the
one slot the user's own words live in; and the instance this client is built for is being
upgraded by the person who decided the order. It can be added later without undoing
anything here (§16). The one real loss is the **web client's users**, who would have seen
the status text and now see nothing — raised as Q1 in §19 with the recommendation to change
the web client instead.

### 5.4 What each viewer sees

Against an upgraded server:

| Viewer | Sees |
|---|---|
| Flaxative with this feature | "Playing Hades" in the places of §9.1, beside the user's custom status where there is room, with a live time in the profile card. |
| Flaxative before this feature | Nothing: its `Presence` drops unknown members. |
| Original web / Electron / Android client | **Nothing**, until the web client is changed to read `activities` (out of scope; §16). The user's custom status as before. |
| The user himself, in Flaxative | His own activity line with a live counter, from his own detection (§9.3) — not from the server. |
| The user himself, on another device | Nothing of the game; and that device no longer disturbs it (per session). |
| Anyone, while the user is invisible or offline | Nothing. |

Against a server without the capability: nobody but the user sees anything (§5.3).

### 5.5 Confirmed against the server branch (the plan's Task 1)

Read on 2026-11-21, read only, at commit `217c77735` of `feature/presence-activities` (its only
commit; the working tree was clean, so nothing here is "in progress"). File and line for each
row: *spikes §1*. The owner then merged the branch as `a654f1286`, whose activity patch is
that of `217c77735` rebased onto an upstream sync; the plan's Task 19 repeated every row there
(*spikes §1.5*, with the lines that moved) and the last column says what it found.

| # | Detail | Built on (after Task 1) | At `217c77735` | At the merged `a654f1286` |
|---|---|---|---|---|
| W1 | The capability flag: its name and where it is published | discovery at start, replaced by READY on every connection (§5.1) | `features.presence_activities: true` in `/.well-known/fluxer` **and** `gateway_features: ["presence_activities"]` in READY. **Differs** from the assumption (discovery only): better | confirmed, unchanged |
| W2 | Names and types: `activities`, `type`, `name`, `started_at`; the time's format; whether `started_at` may be left out | as §5.1 | names as assumed; `type` an integer; `started_at` a non-negative integer of Unix milliseconds, **optional** (absent or `null`); a string is invalid. **Differs** from the work seen in progress (required): as the client wanted | confirmed, unchanged |
| W3 | `name`: limit and unit, normalisation, moderation; what a refused entry does to the stored value | 1–128 UTF-16 code units; one frame when one game replaces another (§5.2's conditional rule) | normalised like a custom status text, 1–128 **UTF-16 code units**, moderated; a refused value **clears** the session's activities, nothing answered; the same input again is a no-op. **Differs** (refused kept → refused clears) | confirmed, unchanged |
| W4 | `started_at` bounds and what out-of-range does | sent when the game is at most 364 days old, else left out | up to 24 h ahead **clamped** to now; further ahead, older than **365 days**, negative or non-integer refused (→ cleared). **Differs** (60 s / 7 days) | confirmed, unchanged |
| W5 | Omitted keeps; `[]` and `null` clear; the same in Identify's `presence` and in op 3; more than one entry | as stated; the client never sends more than one | as stated; Identify's missing, `null` or malformed value starts the session with none; more than one entry is invalid (→ cleared); an entry of another non-negative integer type is dropped | confirmed, unchanged |
| W6 | Which objects carry the field, whether it is always present, and how several sessions flatten | every presence object; a missing key reads as none | one builder for all presence objects, with the key; **except** the member-list row of a member whose presence the guild does not hold (no key). The session that set its activities most recently among online, idle and do-not-disturb sessions | confirmed, unchanged |
| W7 | Hidden for invisible, offline and profile-restricted users; whether the user's own sessions receive his presence | hidden; the own line never relies on an echo | hidden for all three; a user never receives his own presence (documentation) | confirmed; the upstream sync also makes the hiding prompter (a change of profile restriction republishes at once; an account set to invisible starts invisible) |
| W8 | Lifetime: kept across a resume; gone how long after a dead connection; across a node drain | kept on resume; gone with the session | kept on resume and across a drain or transfer; a dead connection shows offline (so no activity) after 5 s and the session is resumable for 60 s; never saved | confirmed, unchanged |
| W9 | The op 3 limit and what "dropped" means for the stored presence | 5 per 20 s; a dropped command changes nothing | unchanged: 5 per connection per rolling 20 s, excess dropped | confirmed, unchanged |
| W10 | Whether the server keeps a session's activities while its status is invisible | irrelevant to the client, which sends `[]` while invisible; recorded for the devserver | kept and hidden: an invisible session contributes none | confirmed, unchanged |

What the requests to the server work became: **`started_at` optional** — done; **a capability
flag**, ideally in READY as well as discovery — done, both; **a refused entry clears** — done,
and a time up to 24 hours ahead is clamped to now. Nothing is left to ask of the server.

## 6. Detection

### 6.0 The rule: process facts, not focus

**A game is "being played" while a process that belongs to it runs.** Focus and fullscreen
are not used anywhere in v1, because:

| Desktop | Can a program learn which window is focused? | Evidence |
|---|---|---|
| Windows | yes (`GetForegroundWindow`, `GetWindowThreadProcessId`) | doc |
| X11 | yes (`_NET_ACTIVE_WINDOW`, `_NET_WM_PID`) | doc |
| **KDE Plasma, Wayland** | **no.** KWin implements neither `zwlr_foreign_toplevel_management_v1` nor `ext_foreign_toplevel_list_v1`; its own `org_kde_plasma_window_management` is granted only to clients whose desktop file is allowed (`X-KDE-Wayland-Interfaces`); the remaining way is loading a KWin script over D-Bus that reports `workspace.activeWindow` back (what `kdotool` does) — a temporary script file, lost when KWin restarts, with an open crash report against `callDBus` | doc (protocol support table, KWin scripting API); secondary (the rest) |
| GNOME, Wayland | **no.** `org.gnome.Shell.Introspect.GetWindows` answers only two allow-listed portal back ends; no protocol | doc (gnome-shell `introspect.js`) |
| Sway, Hyprland, niri, labwc, river | partly: `zwlr_foreign_toplevel_management_v1` gives `activated`, `fullscreen`, app id and title, but **no process id** | doc |
| XWayland windows under any Wayland desktop | no: `_NET_ACTIVE_WINDOW` is None whenever a native window has focus | secondary |

A rule that works on Windows and silently not on Charles's desktop was already rejected by
the overlay (Overlay §7). A KWin script is not used: it is a compositor-specific hack for a
gain (telling a focused game from a background one) that the process rule does not need.

**What the process rule costs — plainly:**

- A game left running in the background or paused for hours shows as played for hours. The
  client cannot tell, on any desktop it treats equally. The user's status still goes idle by
  the existing rule; the activity stays.
- Steam sells software too (Wallpaper Engine, Blender, SteamVR). It is detected like a game.
  The per-game hide list is the answer (§9); no list of "real games" is bundled.
- Launchers and helpers must not count: handled by requiring a Steam app id (never Steam
  itself), by a small bundled **ignore list** of executables (`steam`, `steamwebhelper`,
  `reaper`, `pressure-vessel-*`, `wineserver`, `services.exe`, `explorer.exe`, `gamescope`,
  `mangohud`, crash handlers, anti-cheat launchers), and by the timing rule below.
- Two games at once: the most recently started one that is not hidden is the activity.

**Timing** (in `fluxer-core`, with the scan times as input; revised by #1549): a game
appears on the **first scan** that sees it and disappears on the **first scan** that misses
it (`SCANS_IN` = `MISSES_OUT` = 1). Scans are **5 seconds** apart while no game counts as
running and **10 seconds** apart while one does, on every platform: a start shows within
5 seconds and a stop within 10, and a game being played is looked at half as often. The
earlier rule (two scans in, two out, 15 seconds apart: 15 to 30 seconds either way) was too
slow. Accepted trade-off: a launcher or updater that relaunches the game between two scans
is a stop and a new start, so the game's start time resets. Installers and launch wrappers
are kept out by the Steam app id and the ignore list, not by time. The start time is the process's own start time
where the platform gives it without a handle (Linux), else the first scan that saw it — so
on Linux the time played survives a restart of the client.

**Heuristics rejected**: fullscreen plus GPU use (a video player and a browser qualify; not
available on Wayland; GPU use per process needs vendor APIs); window titles (contain
documents, URLs and account names); a bundled list of known game executables (the only large
one is Discord's "detectable applications", which has no licence for reuse and whose
developer policy forbids scraping — secondary; no openly licensed equivalent was found).

### 6.1 Windows

| Step | Calls | Access needed |
|---|---|---|
| Which Steam app runs | registry `HKCU\Software\Valve\Steam`: `RunningAppID` and `Apps\<appid>\Running` *(unverified: no documentation exists; Task 2's probe confirms on Charles's machine)*, watched with `RegNotifyChangeKeyValue` — no polling for Steam | the user's own registry hive |
| Fallback if those values are not there | `CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS)`: a process whose ancestor chain (`th32ParentProcessID`) reaches `steam.exe`, that is not on the ignore list | **no process handle** (doc) |
| Steam's folder and libraries | `HKCU\Software\Valve\Steam\SteamPath` (secondary), `steamapps/libraryfolders.vdf`, `steamapps/appmanifest_<appid>.acf` | files |
| Added games | the snapshot's `szExeFile` (file name only) against the user's list; scanned on the runtime's timer (§6.0) **only while the list is not empty** | no process handle |
| The game's window, for quick share and only then | the share's own window list (`GetWindowThreadProcessId` per window, no access right needed: doc) matched to the game's process ids from the snapshot | none |
| Full path of a process | `OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION)` + `QueryFullProcessImageNameW`, **only** for processes that own a visible top-level window, **only** in "Add a game" and in the parent-chain fallback, cached per process | limited query (doc: the one right that is not denied for protected processes; the capture code already uses exactly this in `desktop/win.rs`) |

No `SetWinEventHook` and no other hook (Overlay §12.1 stays whole; the out-of-context
foreground hook injects nothing — doc — but focus is not used, so it is not needed). Whether
a kernel anti-cheat objects to a limited-query handle from another program is *(unverified)*;
Task Manager, Steam and Discord all open one. A refused open is treated as "unknown" and
never retried in a loop.

Epic (`C:\ProgramData\Epic\EpicGamesLauncher\Data\Manifests\*.item`: `DisplayName`,
`InstallLocation`), GOG (`HKLM\Software\GOG.com\Games\<id>`: `gameName`, `path`, `exe`) and
Battle.net are **not in v1** (secondary sources only; each needs path matching, hence a
handle per candidate). Their games are covered by "Add a game"; automatic support is §16.

### 6.2 Linux — the same on Wayland and X11

One scan of `/proc` every 5 seconds (10 while a game runs, §6.0), own user's processes only
(#1549 measured a release build over 403 processes in a private pid namespace: 0.06 ms
when nothing is new, 6.8 ms median when every process is new and has its files read):

- New process ids (not seen in the last scan, keyed by pid and start time) have their
  `environ` read **once**; known ones are only checked for existence. While a game runs and
  nothing starts, a scan is one directory listing.
- **Steam**: a process whose environment has `SteamAppId` (or `SteamGameId`,
  `STEAM_COMPAT_APP_ID`) with a non-zero id belongs to that Steam app — native games and
  Proton games alike, since Steam sets it for the whole launch tree (secondary for
  `SteamAppId` and `STEAM_COMPAT_APP_ID`; `SteamGameId` *(unverified)*). Fallback when the
  environment cannot be read: the launch wrapper's command line, `reaper SteamLaunch
  AppId=<id> -- …` (secondary; the format has changed over time).
- **Under Proton** the process's executable is Wine's loader and its command line holds a
  Windows path *(unverified in detail)*. Neither matters for Steam games: the app id comes
  from the environment and the name from the manifest. For added games the match is on the
  last path component of the command line's first argument, lower-cased, with either
  separator, and on `comm`.
- **Reading `environ`** is allowed for same-user processes that are dumpable (doc: `proc(5)`,
  `ptrace(2)` read check); it holds the environment at `execve` only. `hidepid` does not hide
  the user's own processes (doc).
- **Flatpak Steam**: its processes are visible in the host's `/proc` under host ids (doc:
  `pid_namespaces(7)`). Whether their `environ` is readable from outside the sandbox depends
  on the user-namespace rule of the read check *(unverified)*; if not, the `reaper` command
  line is the fallback. Library roots: `~/.local/share/Steam`, `~/.steam/steam`,
  `~/.var/app/com.valvesoftware.Steam/.local/share/Steam`, the Snap path *(unverified
  paths)*, plus every folder in `libraryfolders.vdf`.
- **Non-Steam shortcuts** in Steam carry generated ids with no manifest *(unverified what
  the variables hold)*: no name, so not shown; they appear as candidates in "Add a game".
- **Lutris** (`LUTRIS_GAME_UUID`), **Heroic** (`HEROIC_APP_NAME`, `HEROIC_APP_RUNNER`),
  **umu** (`GAMEID`) mark their games' processes (secondary; doc for umu), but the display
  name sits in each launcher's own database. Not in v1: covered by "Add a game"; §16.
- **GameMode** (`com.feralinteractive.GameMode`: `ListGames`, `GameRegistered`) is a clean
  "this process is a game" signal for games that opt in (doc: its source). Not in v1 (it
  names an executable, not a game; calling it may start the daemon); §16.
- **Native games outside any launcher**: "Add a game".

### 6.3 What Wayland changes

Nothing for detection (§6.2 needs no display). It changes quick share (§10) and nothing
else. X11 sessions get the same detection and a better quick share.

### 6.4 gamescope

- **Nested** (a game inside a gamescope window on the desktop): the game's processes are
  ordinary processes with the Steam environment; detection is unchanged. `gamescope` itself
  is on the ignore list.
- **Session / Steam Deck Game Mode**: process detection would work the same; gamescope's own
  focus properties (`GAMESCOPE_FOCUSED_APP` on its Xwayland root: doc, its source) are not
  used. Not a tested target, like the overlay there.

### 6.5 "Not available"

Detection reports `Unavailable(reason)` and the settings say why: the client itself runs in
a Flatpak or Snap sandbox (it cannot see the host's processes); `/proc` gives nothing;
`FLUXER_GAMES_FORBID` is set; `--no-games`.

## 7. Games the user adds

"Add a game" lists the candidates the detector can name **locally**: running processes of
the user that are not on the ignore list and not already a detected game, newest first, as
executable names (on Windows only processes that own a visible window), with a filter box.
The user picks one and types the name to show (prefilled with the executable's name without
its extension). Stored as `{ exe, name }`. The list is built on demand when the dialog
opens, shown only there, never stored and never logged. An added game matches by executable
name; two programs with the same file name are the same game.

## 8. Names and icons

- **Steam**: `name` from `appmanifest_<appid>.acf` in the library that holds the app (the
  file format — Valve's text KeyValues — is *(unverified against Valve's documentation)*;
  Task 2 pins it with fixtures). No manifest, no name, not shown. Never the window title,
  never the executable's name for a Steam game.
- **Added games**: the name the user typed.
- **Icon**: the controller icon from the client's own icon set, in v1, everywhere. No art:
  - downloading capsules or icons from Steam's CDN would make every **viewer's** client call
    a third party with the app id of what a friend is playing, and Valve's terms neither
    permit nor forbid hot-linking those images (doc: the Web API terms and branding
    guidelines are silent);
  - Steam's local `appcache/librarycache` has the player's own art, but only on the player's
    machine, and its layout changed recently *(unverified)*.
  The `activities` entry could carry an image reference later (unknown members are ignored
  by every reader, §5.1); what is missing is a decision about who fetches what from where.
  That is §16.
  *Amended 2026-11-28:* decided in `2026-11-28-fluxer-native-game-icons-design.md`: the server
  fetches Steam's square icon and the entry carries its stored hash (`icon`); viewers load it
  from the instance's media host only.

## 9. Privacy and what is shown

### 9.1 What others see (Flaxative)

`presence::activity_of(app, user) -> Option<ActivityView { name, started_at }>` reads the
store (§13); it is none for users who show as offline. With a real field **a custom status
and a game can both exist**, so every place says which one it shows:

*Amended 2026-12-02 (#1537):* a community's **member list row** (and so its Activity card)
no longer reads `activity_of`: it shows the first activity of the presence its own list entry
carried (`selectors::members::MemberGroup::lines`), as its status and custom status, so it
never shows a game on a row the list puts under "Offline". Every other place below keeps the
account-wide store.

| Place | Room | With a game only | With a custom status and a game |
|---|---|---|---|
| **Member list row** | one line under the name | controller icon + "Playing Hades" on the line | **the custom status keeps the line**; a small controller icon at the row's trailing edge, tooltip "Playing Hades" |
| **DM list row** (1:1 DMs; group DMs show none, as today) | one line | as the member row | as the member row |
| **Friends list row** | one line | as the member row | as the member row |
| **Profile popout** | cards | a "Playing" card — controller icon, "Hades", a live time — in the style of the voice activity card (`profile_popout::voice_card`), placed before it | **both**: the custom status where it is today, and the card |
| **Profile modal** | cards | the same card | both |
| **Sidebar voice rows** (`voice_participants.rs`) | a second, muted line under the name | "Hades" (name only, ellipsised) | "Hades": a custom status was never shown here |
| **Call tiles** | a second, muted line under the name label | "Hades", ellipsised; left out on tiles too small to carry a second line | the same |
| **Own user area** | one line under the name | the own activity line (§9.3) | **the game takes the line** while one is detected — it is the control (menu, "why not shown"); the custom status stays visible in the status popout the area opens |

- **Why the custom status wins the single line** in other people's rows: it is what the
  person wrote on purpose, and the game is still one glance away (the icon) or one click
  away (the card). The reverse is Q2 in §19.
- **Time**: shown in the profile card and the own line only, as a counter from
  `started_at` — `0:42`, `25:07`, `1:25:07` — advanced once a second by the clock the call
  timer already uses, and only while the card or line is on screen. (Changed by #1257: the
  member list's row now adds the time to the minute, "Playing Hades · 1h 23m", redrawn once
  when a minute of play turns; the DM and friends rows still show none.) Rows show no time: a
  per-second redraw of every member row is not worth it. No `started_at`: the name alone.
- Rows without an activity keep today's height and look; no golden image without an
  activity changes.
- **Web, Electron and Android viewers see none of this** until the web client is changed
  (§5.4).

### 9.2 Settings → Privacy & safety → Game activity

A new section `section!("game-activity", "Game activity", 12)` after the placeholder
"Activity sharing" (which belongs to sub-project 7 and is something else: the original's
"Active now").

| Control | Kind | Default | Notes |
|---|---|---|---|
| "Detect the games I run" | switch | **off** | "Flaxative looks at the programs you are running on this computer to see whether one is a game. Nothing leaves this computer unless the next switch is on." Off = no scan at all. |
| availability notice | text | | only when detection is unavailable (§6.5) |
| "Show what I'm playing to others" | switch | on | only with the first. Help: "Others see 'Playing <game>' and since when. Nothing else is sent." **Disabled on a server without the capability**, with the note of §5.3. |
| "Show how long I've been playing" | switch | on | off sends the name without a start time |
| "Now" | text | | the detected game and its time, or "No game detected" |
| "Games" | list | | every game detected this session and every hidden or added one: name, source ("Steam" / "Added"), a "Show as activity" switch, and "Remove" for added ones |
| "Add a game" | button | | §7 |
| "Stream button" | switch | on | "Offer 'Stream <game>' while I'm in a voice channel" |
| "Stream with" | pick list | "Gaming preset" | or "My current stream settings" |
| help text | text | | "People using the web app don't see game activity yet." |

Stored as `[games]` in `settings.toml` (local to this machine, mode 0600, like every local
table): `detect`, `share`, `show_elapsed`, `hidden: [GameKey]`, `added: [{exe, name}]`,
`quick_share`, `quick_share_profile`, `notice_seen`. `GameKey` is `steam:<appid>` or
`exe:<name>`. No history of what was played is kept: "detected this session" is memory only.

**First run**: because the feature is off and does not scan, it cannot notice a game by
itself. Once, on an instance that has the capability, the user area's popout shows a notice
— "New: show the game you're playing" with "Set up" (opens the section) and "No thanks" —
and never again (`notice_seen`).

### 9.3 The own activity line

In the user area, under the name (§9.1): the controller icon, "Hades", a live counter. It
comes from the client's own detection, never from the server. A click opens a small menu:
"Don't show Hades", "Stop showing games" (turns "Show to others" off), "Stream Hades" (when
in voice), "Game activity settings". When the activity is detected but not broadcast, the
line says why in muted text: "Only you can see this" (sharing off, or the game is hidden),
"Not shown while you are invisible", "Only you can see this — this server does not support
game activity".

### 9.4 Rules

- **Only two things ever leave the machine**: the display name of one game and the moment
  it started (to the second), in the `activities` entry. No executable name, path, window
  title, process list, app id, launcher, or anything about any other process. An added game
  sends the name the user typed. Nothing goes into the custom status or the account's
  settings.
  *Amended 2026-11-28 (Charles: "yes"):* on a server that advertises `game_icons`, a Steam
  game's entry also carries its Steam app id (`steam_app_id`), so the server can show the
  game's icon; three things then leave the machine. Hand-added games send nothing new, and
  logs still name no app id. See `2026-11-28-fluxer-native-game-icons-design.md` §5.1 and §5.4.
- **Invisible** never broadcasts: the frame carries `[]`, and the server hides activities of
  invisible users as well. Do not disturb broadcasts like online.
- **Hidden games** are still detected (quick share and the overlay rule work for them) and
  never broadcast; hiding one that is showing clears it at once (§5.2).
- **Logs: no game is ever named, at any level.** Logs are pasted into bug reports; a game
  name there is a disclosure nobody chose. They carry the back end, counts, the source kind
  ("steam", "added") and timings. No executable name, path, process id, app id or
  environment value is logged; `Debug` of the detector's types and of the activity types
  prints counts, and the gateway frame log prints an op 3 with its `activities` reduced to
  a count — for the own frame and for other users' presences alike. `--debug-info` gains
  one line: detection on/off/unavailable, the back end, and whether the server has the
  capability. Only `game_probe`, run by the user in his own terminal, prints names.
- **Nothing is written to disk** but the settings of §9.2. Other users' activities are kept
  in memory only, like their statuses.
- **Streamer mode** ("Streaming privacy", sub-project 7) is not built. When it is, the
  activity follows it (not broadcast while it is on). Until then the menu of §9.3 is the
  quick way out. Starting a stream does not change the activity.
- **Who sees it**: exactly the people who can see the user's online status — no more, no
  fewer; there is no per-community choice in v1 (the server publishes one flattened value).

## 10. Quick share

`UserAction::QuickShareGame`. Offered when: `quick_share` is on, a game is detected (hidden
or not), the user is in a voice channel or call, `can_stream` allows it, and no stream of his
is live or starting. It never fires by itself.

**Where**: a "Stream Hades" button in the voice connection panel beside the share button;
the first entry of the share button's menu in the call view; "Stream Hades" in the tray menu
(`TrayAction`, appended); the global shortcut "Stream the game I'm playing"
(`ShortcutAction::QuickShareGame`, id `stream_game`, appended, global-capable, **no default
key**); the own activity line's menu.

**What it starts**: a stream with, for this stream only and without changing the stored
settings (`quick_share_profile = Gaming`): the gaming preset (`StreamingMode::Gaming`:
1440p60 with the entitlement, else 720p30), content hint `Motion`, and stream audio from
**the game's processes only** — `AudioMode::Applications([AppMatch::Pid(p) …])`, which no
path builds today (a window share on Windows currently sends system audio: `golive.rs`,
`stream_audio_rule`).

| Where | The picture | The sound | Steps |
|---|---|---|---|
| **Windows** | the window whose process is one of the game's (the share's source list already carries `pid` per window). Exactly one match → started without the picker. None or several → the picker opens on Applications | WASAPI process loopback of the game's process tree (Windows build 20348 or later; older builds: system audio, as today) | **one** |
| **X11 session** | the same, once window sources carry a process id: `_NET_WM_PID` (doc), and for games in a container (Steam's runtime, Flatpak) the X server's own answer through the XRes extension, since the property holds the id inside the container (secondary; Task 3). No match → the picker | PipeWire, the game's process ids | **one** |
| **KDE Wayland, GNOME, wlroots** | **the system's source dialog; it cannot be skipped or pre-selected.** The ScreenCast portal's `SelectSources` takes source types, `multiple`, `cursor_mode`, `persist_mode` and `restore_token` — no window (doc). The action opens that dialog directly; the user picks the game in it | PipeWire, the game's process ids — chosen without asking, which the ordinary share flow does not do. If no audio stream of those processes exists (ids differ inside a container *(unverified)*): match by the game's binary name, else system audio | **one click, then the system dialog** |
| Exclusive fullscreen (Windows) | whatever the window capturer gives *(unverified)*; the checklist has the box | as above | — |

**Restore tokens, exactly.** `persist_mode` 2 with the single-use `restore_token` returned
by `Start` lets a later session restore "a previously selected source" without the dialog,
"if possible" (doc). For a **monitor** this works on the main portals. For a **window** it
depends on the portal finding the same window again: KDE matches by its internal window
identity, which does not survive the game closing (secondary; reports of it still prompting);
GNOME by app id and a fuzzy title match (secondary); wlroots *(unverified)*. And the capture
path goes through libwebrtc's portal client, which this tree uses without any token; whether
it can take one in and hand the new one out is *(unverified)*. So: **not in v1.** Task 3
finds out; if it can, a later phase adds "Stream my screen without asking" (a monitor,
restored), which is the one case that is reliably one step on Wayland.

On Wayland the shortcut pressed inside a game brings the system dialog up over the game.
That is the platform's design; the settings say so next to the shortcut.

## 11. Overlay tie-in

- `ShowWhen` gains a third value, appended: **`GameRunning`** — "Only while a game is
  running" (stored as `"game_running"`). Not `GameFocused`, the name the overlay's notes
  used: focus is exactly what cannot be known (§6.0), and a value named for it would promise
  it.
- One row in `overlay::visibility::wanted`: with `GameRunning`, hidden unless a game is
  detected (hidden-from-activity games count; this is local) **and** Flaxative's window is
  not focused. New reason `HiddenBecause::NoGame`.
- It needs detection on. With "Detect the games I run" off, the overlay settings show the
  choice with the note "Needs game detection (Privacy & safety → Game activity)" and behave
  as `Unfocused`.
- **Should the overlay on Wayland show only while a game runs?** As a choice, yes — this
  value; as the default, no. The default stays `Unfocused`: the overlay is useful over
  things that are not games, detection is off by default, and a default that needs a second
  feature switched on would make the overlay look broken.

## 12. Safety — the hard rule

Detection **reads lists; it never touches a process**:

- Windows: the process snapshot, the user's registry hive, files of the Steam folder, window
  queries; a handle only as in §6.1 — `PROCESS_QUERY_LIMITED_INFORMATION`, nothing more, only
  for window-owning processes, only in the two named cases. Never `PROCESS_VM_READ`,
  `PROCESS_QUERY_INFORMATION`, `PROCESS_ALL_ACCESS`, never module or heap snapshots
  (`TH32CS_SNAPMODULE`), never a hook, a debugger API, an injected thread or a driver.
- Linux: `readdir` of `/proc`, and `stat`, `comm`, `cmdline`, `environ` of the user's own
  processes. Never `mem`, `maps`, `ptrace`, `process_vm_readv`, signals, `LD_PRELOAD`.
- No elevation; a read that is refused is "unknown", not a reason to ask for more.

Reviewers grep every PR of this sub-project for `PROCESS_VM`, `PROCESS_ALL_ACCESS`,
`PROCESS_QUERY_INFORMATION` (as a whole word), `ReadProcessMemory`, `WriteProcessMemory`,
`CreateRemoteThread`, `SetWindowsHookEx`, `SetWinEventHook`, `TH32CS_SNAPMODULE`, `ptrace`,
`process_vm_`, `/mem`, `/maps`, `LD_PRELOAD`; the acceptance test repeats the grep. Every
`OpenProcess` in the games modules sits in one function with the access right as a tested
constant.

Also: the detector runs on its own thread and a fault in it ends detection, not the client
(`catch_unwind`, reported as unavailable); a manifest, registry value or command line of any
shape never panics it (property tests over the parsers); the scan is bounded (at most 4096
processes and 64 KiB of environment per process are looked at per scan; beyond that it
stops and counts).

## 13. Architecture

```
fluxer-platform::games   GameDetector ── linux (/proc + Steam files) | windows (registry + snapshot) | fake
        │ Vec<SeenGame> per scan, Vec<Candidate> on demand            (I/O; forbid switch first)
        ▼
apps/fluxer::games_rt    one thread; scans only while wanted; no names in logs
        │ CoreEvent::Games(Scan { at, games }) / Availability / Candidates
        ▼
fluxer-core::games       settings, tracker (two-scan rule), rules (current game, privacy), ports
fluxer-core::presence    activity_by_user; frame(): the own `activities`, pacing; activity_of()
fluxer-core::session     the capability flag from discovery
fluxer-core::voice       QuickShareGame → the share with the game profile
fluxer-core::overlay     ShowWhen::GameRunning
        ▼
fluxer-ui                activity lines and cards, the settings section, "Add a game", the stream button
fluxer-proto             Activity; `activities` in Presence and PresenceUpdate; the flag; fixtures
fluxer-devserver         `activities` per session, published, the flag; the `activity` scenarios
```

- **`fluxer-proto`**:
  - `Activity { kind: ActivityKind, name: String, started_at: Option<Timestamp> }` (on the
    wire an integer of Unix milliseconds; read from an integer or an ISO 8601 string),
    `ActivityKind::Playing` (wire `type: 0`). `Activity::from_json(&Value) -> Option<Self>`
    and `activities_from_json(&Value) -> Vec<Activity>` are the lenient readers of §5.1, in
    the manner of `CustomStatus::from_json`: never fail, never panic. `Debug` of `Activity`
    prints no name.
  - `Presence.activities: Vec<Activity>` — `default`, read through the lenient reader, left
    off when empty on writing.
  - `PresenceUpdate.activities: Option<Vec<Activity>>` — `None` writes **no key**,
    `Some(vec![])` writes `[]`, `Some([a])` the entry; `started_at` is left off when none.
    Existing callers and fixtures (which have no key) are unchanged.
  - `WellKnown::presence_activities(&self) -> bool` over `features` (or the READY member,
    as Task 1 finds).
  - Fixtures, **recorded from the server branch's tests or documentation** by Task 1 and
    marked `GUESSED` until then: a `PRESENCE_UPDATE` with an activity, one with a custom
    status and an activity, one with an unknown type and extra members, a READY and a
    member-list update whose presences carry the field, the op 3 frame with a game and with
    `[]`, a discovery document with the flag.
- **`fluxer-core::presence`**: `PresenceState.activity_by_user: HashMap<Snowflake,
  Activity>`, filled and cleared wherever `custom_by_user` is (READY, `GUILD_CREATE`,
  `PRESENCE_UPDATE`, bulk, member-list rows; removed when the user goes offline or the
  presence has none; emptied on logout); `activity_of`; `elapsed_label(started_at, now)`;
  `frame()` as §5.2, asking `games::rules::broadcast`; the pacing's one-shot through
  `effects.schedule`, like the custom status expiry beside it.
  **`fluxer-core::session`**: `presence_activities: bool`, set at discovery beside
  `presigned_uploads`, false after logout.
- **`fluxer-platform::games`** (new; the module pattern of `overlay`):

  ```rust
  pub trait GameDetector: Send {
      /// One look at what runs now. Cheap when nothing started since the last call.
      fn scan(&mut self) -> Result<Vec<SeenGame>, GamesError>;
      /// Running programs the user could add by hand. Built on demand, never cached.
      fn candidates(&mut self) -> Result<Vec<Candidate>, GamesError>;
      /// The user's added games, to match by executable name.
      fn set_added(&mut self, added: &[AddedExe]);
      fn capabilities(&self) -> GamesCapabilities;
  }
  ```

  `SeenGame { key: GameKey, name: String, source: Source, pids: Vec<u32>, started:
  Option<SystemTime> }`; `system_games(options) -> Result<Box<dyn GameDetector>,
  Unavailable>`; `FakeGames` + `FakeGamesControl` (scripted scans, counts of `scan` calls).
  Pure, tested on every OS: `steam::vdf` (the KeyValues reader), `steam::libraries`,
  `steam::manifest`, `proc::environ`, `proc::cmdline` (the Windows-path executable name),
  `proc::starttime`, `ignore` (the list), `windows::ancestry` (over a table of `(pid, ppid,
  exe)`). **`FLUXER_GAMES_FORBID=1`**: `system_games` returns `Unavailable(Forbidden)` before
  it opens `/proc`, the registry or a snapshot; `cargo xtask ci` sets it for everything it
  runs. Linux reads take a root path, so tests point them at a fixture tree and the real
  `/proc` is never the default in a test.
- **`fluxer-core::games`** (new, no I/O, no clock): `settings` (`GamesSettings` in
  `LocalSettings::games`), `tracker` (scans in, `Running { game, since }` out, by the
  two-scan rule), `rules` (`current(app)`, `broadcast(app) -> Broadcast` applying every row
  of §9.4 and §5.3), ports `UserAction::Games`, `CoreEvent::Games`, `Effect::Games
  (GamesCommand::{Watch(bool), SetAdded, ListCandidates})`.
- **`fluxer-devserver`**: `activities` accepted in Identify's presence and in op 3 and held
  **per session** (a second session of the same user is a scenario step); validated as
  §5.1/§5.5; flattened and published in every presence object, `[]` for offline and
  invisible; the flag in discovery, **switchable per scenario** so that the same binary
  plays an upgraded and an unmodified server (which ignores the key and publishes none).
- **`apps/fluxer::games_rt`**: one thread, started the first time detection is wanted, asleep
  between scans, stopped when it is not. It scans when `detect` is on — every 5 s while no
  game runs and every 10 s while one does (§6.0), on every platform.
- **New dependencies**: none in `Cargo.lock` expected. `windows` features
  `Win32_System_Registry`, `Win32_System_Diagnostics_ToolHelp`, `Win32_System_Threading` are
  in the workspace already; `x11rb` gains the feature `res` for Task 15. The KeyValues
  reader is written here (about a hundred lines) instead of adding a crate. Anything else:
  the task stops and asks.

The local status API (`fluxer-status-api`) is unchanged in v1; publishing the game to
companion apps is §16. *Amended 2026-12-03 (#1146, Charles):* the payload now carries the
game, see §16.

## 14. Testing

CI has no games and no Steam; no agent can run Windows code; **and no agent or CI job may
ever list Charles's processes, windows, registry or Steam folders**, nor contact his
server. Everything about the carrier is tested against the devserver; the real server is
checked by Charles after his deploy (§14.2, §15.2).

| Layer | How |
|---|---|
| Proto | The lenient readers: the fixtures; missing key, `null`, a string, an object; entries that are not objects, without a name, with an empty name, with an unknown `type`, with extra members, with a bad `started_at`; a 500-character name; several entries (the first valid one). `PresenceUpdate`: `None` writes no key (today's fixtures still match byte for byte), `Some([])` writes `[]`, an entry without a time writes no `started_at`. The flag: true, false, absent, not a boolean. Property tests: no JSON value panics a reader. `Debug` prints no name. |
| Core | Table tests: the tracker (one scan in, one out, a relaunch a new start, two games); `rules::broadcast` row by row (unsupported, off, share off, no game, hidden, invisible, elapsed off, older than six days); `frame()` with a fake time — no key when unsupported and the existing presence tests untouched, `[]` when nothing shows, the entry, a clear sent at once, shows at least 15 s apart, a pending show dropped when it is no longer wanted, the replace rule Task 1 chose, Identify's presence equal to the frame, **no frame at all while nothing changes for an hour**; the store (`activity_by_user` from each kind of presence object, removed on offline, on an empty array, on logout); `elapsed_label`; settings load and store value by value, an old file; `visibility::wanted` with `GameRunning`; the registries' exhaustiveness tests. Property tests: any event sequence never yields a non-empty `activities` while invisible, off, hidden or unsupported, and never touches `custom_status`. |
| Platform, pure | Parsers over **fixture trees**: `fixtures/games/linux/<case>/proc/<pid>/{environ,cmdline,comm,stat}` and `…/steam/steamapps/{libraryfolders.vdf,appmanifest_*.acf}` for a native game, a Proton game, Flatpak Steam, a non-Steam shortcut, unreadable `environ` with a `reaper` line, Steam alone, a launcher alone; `fixtures/games/windows/<case>.json` (a process table and registry values). Made up from documentation first; replaced by what Charles's `game_probe --fixture` writes (§14.1). Property tests on the readers. |
| Platform, fake | The trait's contract on `FakeGames`; `system_games` under `FLUXER_GAMES_FORBID=1` opens nothing (the Linux back end is given a root that would record an open). |
| Runtime | `apps/fluxer/tests/games_runtime.rs` with the fake detector and a fake clock: nothing scans while off; scan cadence; stop when switched off; a detector panic contained; **no name in the captured log** across a whole run. |
| Devserver | Per behaviour of §5.1/§5.5: omitted keeps, `[]` and `null` clear, per session (a second session's op 3 without the key changes nothing; with its own activity the flattening rule), validation (two entries, an unknown type, a long name, a time out of range), published in each kind of presence object, `[]` for invisible and offline, gone with the session, the sixth op 3 in 20 s dropped; with the flag off: the key ignored, nothing published, no flag in discovery. Tests assert the frames `PresenceWatch::ops()` recorded. |
| UI | Golden images: member row, DM row and friends row with a game, and with a custom status and a game; the profile card alone and beside a custom status; voice row and call tile; the own line in each state of §9.3; the settings section off / on / unavailable / server unsupported; "Add a game"; the stream button. Model tests for every control and for the one-line rule of §9.1. |
| Whole app | The devserver `activity` and `activity_unsupported` scenarios, in-process (the acceptance task). |
| Windows | Compiled and clippy-clean on the Windows runner; logic behind the trait tested everywhere from the JSON fixtures; the real thing checked by Charles with the probe and the checklist. |

Every command an agent runs outside `cargo xtask ci` has `FLUXER_GAMES_FORBID=1` set, with
the overlay, camera and notification switches.

### 14.1 `game_probe` (run by Charles only)

`cargo run -p fluxer-platform --example game_probe -- [--watch] [--why] [--fixture <dir>]`

- Default: what the feature would detect now — per game: the name it would show, the source,
  how many processes, since when. **It prints only what the feature itself would use.**
- `--why`: per detected game, which fact matched (the variable's name, the manifest's file
  name), and counts of what was skipped and why ("212 processes: 3 matched, 9 ignored by the
  list, 200 without a mark"). No name of a process that did not match.
- `--watch`: repeats every 5 s, printing appear and disappear.
- `--fixture <dir>`: writes a fixture tree for the **matched** processes only, with the
  environment cut down to an allow-list of variable names (`SteamAppId`, `SteamGameId`,
  `STEAM_COMPAT_APP_ID`, `STEAM_COMPAT_DATA_PATH` reduced to its last component,
  `LUTRIS_GAME_UUID`, `HEROIC_APP_NAME`, `HEROIC_APP_RUNNER`, `GAMEID`), the command line
  reduced to executable names, and the home directory replaced by `~`. He reads it before
  attaching it to the issue.
- Exits 4 under `FLUXER_GAMES_FORBID`.

### 14.2 Only Charles, on a real machine (→ `docs/acceptance/activity.md`)

Items marked **[server]** need his instance running the server branch (§15.2); everything
else can be checked before the deploy.

- **KDE Wayland**: a native Steam game and a Proton game detected, named, timed; Flatpak
  Steam if he has it; the same game inside a nested gamescope; a game added by hand (a
  Lutris or Heroic one if he has one); "Stream <game>" → the KDE dialog → the game's sound
  only (and what a Proton game's audio match does); the overlay's new value; CPU use of the
  client while a game runs. **[server]**: the activity seen from a second account in
  Flaxative in every place of §9.1, with and without a custom status; the counter there
  against his own; the web client open on the same account (the activity must stay); the
  second account in the web client (nothing, and nothing broken); invisible; kill the
  client mid-game and time the disappearance.
- **Windows**: everything, since nothing was ever run: the probe's registry answer
  (`RunningAppID`), a Steam game detected and named, an added game, one-click stream of a
  windowed, a borderless and a fullscreen game with the game's sound; one game with an
  anti-cheat he already plays (he decides which, and whether) with detection on.
  **[server]**: the activity seen from his Linux machine.
- **X11 session**: one-click stream of a native and a Proton game.
- **Before the deploy**, once: the settings and the own line against his not yet upgraded
  instance (§2 item 9).
- **Not his unless he has the machine**: GNOME, Sway/Hyprland, a Steam Deck — community
  testers; the feature list says "not checked".

## 15. The server change and the rollout

### 15.1 What the server branch does (built in the fork, by its own plan; never here)

Branch `feature/presence-activities` of the owner's fork. This is the proposal the server
work started from, kept here as the client's reference; the branch is the authority and
§5.5 lists what to compare.

- *(Seen in progress on 2026-11-21, differing from the proposal below: `started_at` is an
  integer of Unix milliseconds and required; the session whose activities are published is
  the one that set them most recently; no capability flag yet. §5.5.)*
- *(Merged by the owner as `a654f1286`, 2026-11-21, and re-checked by the plan's Task 19:
  what the branch does is §5.1 and the last column of §5.5, not the proposal below.
  `started_at` an optional integer of Unix milliseconds, 24 hours ahead clamped to 365 days
  back; a refused value clears; the session that set its activities most recently wins; the
  flag in discovery and in READY's `gateway_features`. The touched files are those listed
  below plus `presence_activities.erl`, `presence_update.erl`, `session_init.erl`,
  `session_manager_shard_drain.erl`, `session_ready_dispatch.erl`, `InstanceController.ts`
  and `Discovery.ts` (*spikes §1.5*).)*
- **Client → server** (Identify's `presence` and op 3): `activities?`, an array of at most
  **one** object `{ type: 0, name: string, started_at: ISO 8601 }`. `type` 0 is "playing";
  other types are dropped. `name`: 1–128 characters, normalised and moderated exactly like a
  custom status text. `started_at`: not more than 60 s in the future, not older than 7 days.
  Key omitted keeps the session's activities; `[]` or `null` clears them; an invalid array
  leaves them unchanged (as a rejected custom status does).
- **Stored per session**, beside `status`, `afk` and `mobile` in the presence process's
  session map — not in the user-wide slot and never in the settings. It disappears with the
  session.
- **Published** in every presence object (`PRESENCE_UPDATE`, `PRESENCE_UPDATE_BULK`, READY,
  member-list rows) as `activities: array`, always present; `[]` when the user shows as
  offline or invisible or is profile-restricted. The flattened value is the activities of
  the first session, in the order that already picks the status, that has any. It takes part
  in "did the presence change" and in the presence cache.
- **A capability flag** by which the instance advertises the field.
- **Touched** (as read at ba98441b4): `gateway_handler_dispatch.erl` (parsing),
  `session_lifecycle.erl` (`send_presence_update`), `presence_session.erl` /
  `presence_status.erl` (store, flatten), `presence_payload.erl` (`build/5` → `/6`),
  `presence_broadcast.erl` (`CurrentExternal`), `guild_presence.erl`,
  `guild_member_list_write.erl`; the API's RPC validator (a `validate_activities` request
  beside `validate_custom_status`); `packages/schema`; `fluxer_docs` (commands, events).
- **Compatibility**: an unmodified gateway ignores the key (§4.1); unmodified clients ignore
  the field (Flaxative's `Presence` drops unknown members; the web client's types do not
  read it).

### 15.2 Rollout order

1. **The server branch is reviewed and merged by the owner** in his fork. Nothing in the
   client waits for this: all but two of the plan's tasks are built against the devserver.
2. **Images are built** from the fork's main branch.
3. **The owner deploys.** The gateway restarts: every connected client is disconnected
   briefly and reconnects by itself; a call in progress may drop. Nobody's activity can be
   lost, because none exists yet. From here the instance advertises the capability.
4. **A Flaxative nightly with the feature** is published. Installing it restarts the
   client, which reads the capability at start.
5. The owner runs the **[server]** items of his checklist (§2, §14.2); #872 closes after.

A nightly published **before** step 3 is harmless: it behaves as §5.3 against the old
server, and starts broadcasting after the first restart that follows the deploy.

A server **rollback** is equally safe: the old gateway ignores the key; running clients say
"shown" wrongly until restarted (§5.3).

### 15.3 What each combination does

| Client | Server | Result |
|---|---|---|
| Flaxative with the feature | upgraded | everything in this document |
| Flaxative with the feature | old or unmodified | local only: detection, own line, quick share, overlay rule; settings say the server does not support game activity; no key sent (§5.3) |
| Flaxative without the feature | upgraded | unchanged: sends no key (the server keeps "none"), drops the field it receives |
| Flaxative without the feature | old | unchanged |
| Web / Electron / Android | upgraded | unchanged: sends nothing new, ignores the field; its op 3 no longer affects another session's activity |
| Flaxative with the feature, viewer; the player on the web client | upgraded | nothing to see: the web client detects no games |

## 16. Deferred

| Item | To | What it would need |
|---|---|---|
| The web client drawing `activities` (so web, Electron and Android users see games) | a plan in the server fork, if Charles wants it (Q1) | a field in its presence types and one line in the places it draws a custom status |
| The custom-status carrier, as a fallback for unmodified servers or as "also show it as my status" for web viewers | not planned (§5.3, Appendix A) | the appendix's machinery, a second decoder, a rule against showing a user twice |
| Noticing a server upgrade without a restart | follow-up, or free if the flag is in READY (§5.5 W1) | a re-read of discovery after each new gateway session |
| Epic, GOG, Battle.net (Windows); Lutris, Heroic, umu (Linux); GameMode | follow-up | per launcher: its manifest or database reader with fixtures; on Windows path matching |
| Game art | follow-up; *amended 2026-11-28:* square icons are designed in `2026-11-28-fluxer-native-game-icons-design.md` (cover art stays out) | an image reference in the activity entry (server and client); a decision on who fetches from where (§8) |
| "Stream my screen without asking" on Wayland (restore token for a monitor) | follow-up, if Task 3 says libwebrtc can | token storage per output; a way to revoke |
| Focus-aware rules (activity only for the focused game; overlay only over the focused game) on Windows, X11 and wlroots | not planned | would behave differently on KDE; §6.0 |
| The game in the local status API | done (#1146, 2026-12-03) | one optional field, `VoiceStatusPayload::game` (the display name only), left out of the JSON when there is none; no version bump, since an added optional member is backward compatible (Charles). Absent while detection is off, the game is hidden, the status is invisible or streaming privacy is on (#1146 follow-up) |
| Per-community or per-friend visibility | not planned | a server that publishes different presences to different viewers |
| Other activity types (listening, watching), several entries | not planned | readers already skip what they do not know |
| Steam Deck Game Mode as a tested target | follow-up | a Deck |
| Steam library, account linking, game night (#871) | shelved by Charles | — |
| Rich presence, a Discord-compatible RPC socket | not planned | out of the request |
| Injection-based or driver-based detection | **never** | §12 |

## 17. Risks and what could not be verified

- **The server branch was read only as uncommitted work in progress.** The wire format is
  this document's proposal corrected by what that showed; §5.5 lists ten details to
  compare, three of them not written on the server yet (the flag, the name rules, the time
  window). Until Task 1 has compared, the proto fixtures are marked `GUESSED` and the
  devserver imitates this document, not the server.
- **`started_at` is required in the server work so far.** Unless that changes, the user
  cannot share a game without sharing since when (§5.1, Q9).
- **The feature shows nothing to anyone until the server is deployed**, and nothing to web,
  Electron and Android users after that. The client's release is tied to a server deploy
  with a gateway restart (§15.2).
- **On every other Fluxer instance** (unmodified upstream) the feature is local only, for
  good, unless the change is offered upstream.
- **Clocks.** The time others see is their clock minus the player's `started_at`. A player
  or viewer whose clock is wrong shows a wrong time (clamped at zero); a player whose clock
  runs more than about a minute fast may have new games refused by the server's "not in the
  future" check (§5.5 W4) without any sign.
- **A refused name is invisible to the sender** (moderation, §5.2): his own line says the
  game is shown when it is not.
- **Capability known only at start** (§5.3), if the flag is in discovery.
- **Nothing was observed on a machine.** Every platform fact is from documentation or
  third-party code; the fixtures start as guesses. Task 2's probe, run by Charles, is what
  turns them into facts. Until then Tasks 8 and 9 are built on the documented shape.
- **Windows Steam registry values** (`RunningAppID`, `Apps\<id>\Running`): no source at all
  was found; from memory only. The parent-chain fallback is designed in.
- **Linux**: `SteamGameId`; what non-Steam shortcuts carry; whether Steam's own helpers carry
  a `SteamAppId` (the ignore list assumes they may); the exact shape of a Proton process in
  `/proc`; `environ` of Flatpak-sandboxed processes from the host; the Flatpak and Snap
  library paths; Valve's compat-tool interface document could not be fetched (read through a
  search snippet only).
- **The manifest format** was not read in Valve's documentation (the wiki refused the
  request).
- **Presence fan-out**: one `PRESENCE_UPDATE` per game start and end to everyone subscribed
  — far less than the first draft's one per five minutes. Not measured.
- **Anti-cheat** and a limited-query handle, or a registry watch on Steam's key: believed
  harmless (every launcher does it), unknowable in advance. Detection is off by default.
- **Quick share**: whether libwebrtc's window capturer captures an exclusive-fullscreen game
  on Windows; the process id PipeWire reports for a game inside Steam's container or
  Flatpak; XRes giving the host-side id under XWayland (one report says it can return 0);
  libwebrtc and portal restore tokens; KDE's and wlroots' window restore.
- **KWin scripting** as a focus source was judged from its API documentation and `kdotool`'s
  source, not tried.
- **Discord's list** and its terms: from its developer policy page and third-party copies;
  no legal reading.
- Not found: any statement from Valve about third-party use of store images.

## 18. Feature-list plan (in place of parity)

- New `docs/parity/activity.md`: every row of §3 with done / later + issue / not planned +
  reason; a matrix "platform × detect / name / one-step share" with, per cell, "tested by CI
  on fixtures", "checked by hand on <date, machine>" or "not checked"; the new strings; §16's
  items each with a `follow-up` issue.
- `docs/parity/settings.toml`: hand-kept, fork-less entries for the settings of §9.2, the
  shortcut and the overlay's new value. `docs/parity/overlay.md`: the "only over games" row →
  done, pointing here.
- `xtask parity-check`: sub-project `"12"` (`OWNERS`, the error text, `FINISHED`),
  `activity.md` in `FEATURE_LISTS`; the headers that say "1 to 11".
- The program overview gains row 12; the overlay's row loses "game detection (#872)".

## 19. Open questions for the owner (non-blocking; the recommended answer is what gets built)

**Settled on 2026-11-21 and removed from this list**: how the activity is carried (the
server's `activities` field, first); whether a custom status or the game is broadcast (both
are); the status wording and its 5-minute steps (there is no status text any more).

- **Q1 — People on the web app see no games.** With the field, only Flaxative draws an
  activity. Recommended: **accept that for now, and teach the web client the field in your
  fork when you want it** (a small change there, its own plan). Alternative: Flaxative also
  writes "🎮 Playing …" into your custom status for web viewers (Appendix A) — it takes the
  one slot your own status uses and brings back the 5-minute rewrites; not recommended.
- **Q2 — Custom status and game where there is one line** (member, DM and friends rows).
  Recommended: **the custom status keeps the line and a small controller icon says there is
  a game**; the profile shows both in full. Alternative: the game takes the line and the
  custom status is seen in the profile.
- **Q3 — Servers without the field.** Recommended: **nothing is sent; detection still serves
  the stream button and the overlay; the settings say the server does not support game
  activity** (§5.3). Alternative: build the custom-status carrier as a fallback (about
  three more tasks; matters only for instances you do not run).
- **Q4 — On or off by default.** Recommended: **off**, with a one-time notice; "off" means
  the client does not look at processes at all. Alternative: on for everyone (the other users
  of the instance then broadcast their games after an update without having chosen to).
- **Q5 — Software from Steam** (Wallpaper Engine, Blender). Recommended: **shown like a
  game**, hidden per program by you. Alternative: ask before the first broadcast of every new
  title (safer, but the question appears while you are in the game and the activity stays
  hidden until you answer).
- **Q6 — Background games.** Recommended: **a running game counts as played**, on every
  desktop alike. Alternative: on Windows and X11 only the focused game counts (your KDE
  machine and your Windows machine would then behave differently).
- **Q7 — Launchers in v1.** Recommended: **Steam plus games you add by hand**; Epic, GOG,
  Battle.net, Lutris and Heroic later. Alternative: add one of them now (about one task each).
- **Q8 — Logs.** Recommended: **no game is named in a log, ever** — yours or anyone else's;
  the probe is the diagnosis tool. Alternative: names at debug level (easier bug reports,
  and a game name in every pasted log).
- **Q9 — The time.** Recommended: **others see a running counter in your profile, from the
  exact second the game started; rows show the name only; a switch sends no time at all**.
  Alternatives: round the start to five minutes; show the time in rows too. **The switch
  depends on the server**: its work in progress requires a start time, so unless that is
  made optional there (asked for, §5.5 W2) the switch is not built and the time is always
  shared with the name.
- **Q10 — Quick share's quality.** Recommended: **the gaming preset for that stream only**,
  your stored stream settings untouched. Alternative: always your current settings.
- **Q11 — The stream shortcut.** Recommended: **no default key** (on Wayland it opens the
  system dialog over the game). Alternative: Ctrl+Shift+G.
- **Q12 — The overlay.** Recommended: **add "Only while a game is running" as a choice; the
  default stays "only while Flaxative is not focused"**. Alternative: make it the default
  when detection is on.
- **Q13 — Your runs.** Recommended: when Task 2 asks, you run `game_probe --why` and
  `game_probe --fixture` with one native and one Proton game on KDE and one Steam game on
  Windows (about ten minutes each), read the fixture and attach it; after your server
  deploy, the **[server]** items of `docs/acceptance/activity.md`, and the rest of it at
  the end. None blocks the build.

## 20. Sources

Issues #872 (and its comment of 2026-11-20), #705, #871. Overlay design §7, §12.1, §15, §18.

Server and original client at ba98441b4: `fluxer_gateway/src/presence/{presence_payload,
presence_update,presence_broadcast,presence}.erl`, `gateway/gateway_handler_dispatch.erl`,
`session/{session_lifecycle,session_connection_presence,session_init}.erl`,
`utils/{custom_status_validation,custom_status_expiry}.erl`;
`fluxer_api/src/api/user/services/{CustomStatusValidator,UserAccountSettingsService}.ts`,
`rpc/RpcService.ts`; `packages/schema/src/domains/user/UserRequestSchemas.ts`,
`primitives/SchemaPrimitives.ts`; `fluxer_docs/src/content/docs/gateway/{commands,events,
limits-and-rate-limits}.md`; `fluxer_app/src/features/presence/state/LocalPresence.ts`,
`gateway/transport/GatewaySocket.ts`, `user/state/CustomStatus.ts`;
`fluxer_desktop/src/main/StreamerModeProcessDetection.ts`, `engine/GatewayClient.ts`.

The native tree at 2a0ecbdd6: `crates/fluxer-proto/src/{models/presence.rs,
gateway/identify.rs,status.rs}`; `crates/fluxer-core/src/{presence.rs,persist.rs,
settings_tabs.rs}`, `overlay/{settings,visibility}.rs`, `shell/{ports,keybinds,tray}.rs`,
`voice/{port.rs,settings.rs}`, `voice/stream/{golive,params}.rs`, `selectors/{voice,profile,
sidebar}.rs`; `crates/fluxer-ui/src/screens/main/{status_popout,member_list,user_area,
profile_popout,voice_participants}.rs`, `call/tile.rs`, `screenshare/picker.rs`;
`crates/fluxer-capture/src/{screen,audio}.rs`, `desktop/{win,linux}.rs`, `wasapi/`;
`crates/fluxer-platform/src/overlay/mod.rs`, `idle.rs`; `crates/fluxer-devserver/src/presence.rs`;
`xtask/src/main.rs`.

Platform documents read on 2026-11-21: Microsoft Learn (`GetWindowThreadProcessId`,
`QueryFullProcessImageNameW`, process security and access rights,
`CreateToolhelp32Snapshot`, `PROCESSENTRY32W`, `SetWinEventHook`, out-of-context hooks,
`QUERY_USER_NOTIFICATION_STATE`); man7.org (`proc_pid_environ(5)`, `ptrace(2)`, `proc(5)`,
`pid_namespaces(7)`); docs.kernel.org (`proc`); wayland.app (`wlr-foreign-toplevel-management`,
`ext-foreign-toplevel-list`, with their compositor support tables); develop.kde.org (KWin
scripting API); GNOME/gnome-shell `js/misc/introspect.js`; the EWMH specification;
ValveSoftware/gamescope (`steamcompmgr.cpp`, README); the xdg-desktop-portal ScreenCast
documentation (version 6); FeralInteractive/gamemode `gamemode-dbus.c`; umu-launcher's manual;
xdg-desktop-portal-wlr release notes; the Steam Web API terms and branding guidelines.
Secondary: the `game-detector`, `game-scanner`, `steamlocate`, `ludusavi` and `kdotool`
crates' sources; GameFinder's wiki; KDE and freedesktop bug trackers; community Steam logs;
arRPC. Not fetched (refused or not found): Valve's compat-tool interface document and its
developer wiki; PCGamingWiki's licence page.

The server branch `feature/presence-activities` at `~/src/fluxer-activities`, uncommitted
work in progress on top of ba98441b4, read only on 2026-11-21:
`fluxer_gateway/src/presence/{presence_activities,presence_update,presence_payload}.erl`,
`utils/presence_activities_validation.erl`, `gateway/gateway_handler_dispatch.erl`,
`session/session_lifecycle.erl`, `test/presence_activities_tests.erl`.

## Appendix A — The custom-status carrier (analysed, not built)

The first draft of this document recommended carrying the activity in the user's custom
status, written over the live connection only, so that it would work on an unmodified
server and for every client. The owner chose the server field instead (§5). The analysis is
kept because it took reading the server to obtain, and because it is what a fallback (§5.3,
Q1, Q3) would be built from. **Nothing in this appendix is in the plan.**

### A.1 How the server treats a custom status (source, ba98441b4)

- **Custom status**: `{ text (1–128 characters, normalised), emoji_name (one Unicode emoji)
  or emoji_id, expires_at (must be in the future) }`
  (`packages/schema/.../UserRequestSchemas.ts`). The text is normalised: control characters,
  zero-width joiners, word joiners, bidi controls and variation selectors are removed
  (`SchemaPrimitives.ts`) — so no invisible marker survives in it — and it passes the
  instance's content moderation scan (`CustomStatusValidator.ts`); a rejected status leaves
  the previous one in place and the client is not told.
- **Two ways to set it, and they differ.** `PATCH /users/@me/settings {custom_status}` saves
  it in the account's settings and syncs it to every device. **Op 3 with `custom_status`**
  replaces only the live value held by the user's presence process
  (`presence_update:maybe_handle_custom_status`): it is validated, published, and **not
  saved**. Omitting the key keeps the current value; `null` clears it.
- **It is one slot per user, not per session.** Any session's op 3 that carries
  `custom_status` overwrites it. The web client sends its saved custom status with every
  op 3 it sends (idle, away and layout changes: `presence/state/LocalPresence.ts`,
  `GatewaySocket.ts:577`), and a `USER_SETTINGS_UPDATE` that contains the key resets the live
  value to the saved one (`presence_update:handle_user_settings_update`).
- **How long it lives**: until replaced, until `expires_at` (the presence process clears it
  with a timer: `custom_status_expiry.erl`), or until the user's last session is gone (a new
  presence process starts from the saved status).

### A.2 The design that was not built

While an activity is to be shown, the op 3 frame's `custom_status` would be:

```
emoji_name: "🎮"            (U+1F3AE; one emoji, no variation selector)
text:       "Playing Hades · 1 h 25 min"
expires_at: the time of writing + 15 minutes
```

- The time played rounded down to 5 minutes; the name ellipsised to fit 128 characters;
  whether the normalisation keeps "·" was never checked (fallback " - ").
- **Keep-alive**: written again every 5 minutes with a new expiry and the new time.
- **The expiry as crash guard**: with another session of the account still online, the
  server clears the status by itself within 15 minutes.
- **Repair**: another session of the same account or any settings change replaces the slot
  with the saved status; the client writes the activity again on `USER_SETTINGS_UPDATE` and
  otherwise at the next keep-alive — so up to 5 minutes without it at a time.
- **End and connect**: the frame returns to the saved custom status or an explicit `null`;
  the first frame after READY always carries `custom_status` explicitly.
- **Against a status the user set** (one slot): `KeepMine` (default: the activity is not
  broadcast while a saved custom status exists) or `ShowGame`.
- **Viewers**: every client shows "🎮 Playing Hades · 1 h 25 min" as the custom status;
  Flaxative recognises it by the convention alone (the emoji is 🎮 and the text starts with
  "Playing ") and draws it as an activity; someone typing that by hand gets the same
  rendering.

### A.3 Why it lost, and what building it later would cost

It gives up status and game together, a live counter for others, and reliability whenever
another device of the user is open; and it writes into the slot the user's own words live
in. It wins only on reach (every client, every server). As a fallback beside the field it
would need: the convention's encoder and decoder in `fluxer-proto`; the keep-alive, expiry
and repair in `presence::frame`; the devserver treating op 3's custom status as A.1; a rule
that a user who has both a field activity and a convention status is shown once; and a
setting. About three tasks. Open points it would have had to settle from the server's
source first: that op 3's custom status is never saved on any path (resume, node drain);
whether every `USER_SETTINGS_UPDATE` carries the key; what the moderation scan does with
real game names.
