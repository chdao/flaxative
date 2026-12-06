# Game activity spikes

Findings of the spike tasks of the game activity plan
(`docs/superpowers/plans/2026-11-21-game-activity.md`), one section per spike task, cited by the
plan and later tasks as *spikes §n*. Each section says what was read, at which commit, and what
later tasks should build on.

## 1. The wire format against the server branch (Activity 1, #1108)

**Verdict: the branch is committed, and it carries the activity as spec §5.1 assumed in its
shape, with four differences in its rules, all in the client's favour.** `started_at` is
**optional** (W2); a refused value **clears** the session's activities instead of keeping them
(W3); the time window is "at most 24 h ahead (clamped to now), at most 365 days old" instead of
"60 s ahead, 7 days old" (W4); and the capability flag exists, **in both** the discovery
document and READY (W1). Nothing in the branch needs a question to the owner; the plan's
fallbacks for "optional", "clears" and "flag in READY" apply (below).

**Re-checked at the merged commit (Activity 19, #1125; §1.5): nothing changed.** The owner
merged the branch into the fork's `main` as **`a654f1286`** (pull request 9); its tree is that of
`b41d06230`, a rebase of `217c77735` onto the 2026-11-20 upstream sync whose activity patch is
the same line for line. Every row of §1.1 holds at `a654f1286` (its last column gives the lines
that moved), every fixture of §1.2 was checked member by member against the merged source, and
`fixtures/gateway/ACTIVITIES_GUESSED` is removed.

What was read, read only, with `GIT_OPTIONAL_LOCKS=0` and no fetch: `~/src/fluxer-activities`,
branch `feature/presence-activities` at **`217c77735`** ("presence: per-session \"playing\"
activities", 2026-11-21 01:49 -05:00), the only commit on the branch after `ba98441b4`. The
working tree was clean, so nothing below is "in progress": every row is **confirmed at
`217c77735`**. Files cited by path and line at that commit (`git show 217c77735:<path>`):
the gateway (`fluxer_gateway/src/...`), its tests (`fluxer_gateway/test/presence_activities_tests.erl`),
the schema package (`packages/schema/src/domains/user/PresenceActivitySchemas.ts` and its
`.test.ts`), the API validator (`fluxer_api/src/api/user/services/PresenceActivitiesValidator.ts`)
and the documentation (`fluxer_docs/src/content/docs/gateway/{commands,events}.md`,
`http-api/instance.mdx`). Paths below drop the `fluxer_gateway/src/` and
`fluxer_docs/src/content/docs/` prefixes. Nothing was built or run there, and the live
instance was not contacted.

### 1.1 W1–W10

| # | Assumed in spec §5.5 | At `217c77735` | Differs | At the merged commit `a654f1286` (Activity 19) |
|---|---|---|---|---|
| W1 | `features.presence_activities: true` in `/.well-known/fluxer`; READY "would be better" | **Both.** Discovery: `features.presence_activities`, an optional boolean, "missing means false" (`packages/schema/src/domains/instance/InstanceSchemas.ts:219`, `http-api/instance.mdx:123`), set to a constant `true` by the API (`fluxer_api/src/api/instance/InstanceController.ts:113`) and listed among the feature keys (`packages/instance_bootstrap/src/Discovery.ts:77`). READY: a new top-level `gateway_features: ["presence_activities"]` (`session/session_ready_dispatch.erl:154,159-161`; `gateway/events.md:150`), "so a client learns of an upgrade on reconnect". The documentation says a client needs both: "Only instances whose discovery document has `features.presence_activities` set, and whose Ready lists `presence_activities` in `gateway_features`, accept it" (`gateway/commands.md:168-172`) | **Yes (better):** also in READY. Tasks 4 and 6 read both (§1.3) | Confirmed, unchanged. Lines moved by the upstream sync: `InstanceSchemas.ts:270`, `http-api/instance.mdx:158`, `InstanceController.ts:139`, `Discovery.ts:81`; `session_ready_dispatch.erl:154,159-161`, `gateway/events.md:150`, `gateway/commands.md:168-172` unchanged |
| W2 | `activities`, `type`, `name`, `started_at`; integer Unix ms; client wants `started_at` optional | Names as assumed. `type` an integer, `0` playing; `name` a string; `started_at` a non-negative integer of **Unix milliseconds**, **optional**: absent or `null` means "no time" (`presence/presence_activities.erl:69-83`; tests `started_at_is_optional_test`, `presence_activities_tests.erl:48-53`; schema `PresenceActivitySchemas.ts:45-60` `NonNegativeSafeIntegerType.nullish()`). A string, a fraction or a negative number is **invalid** (tests `:29-46`). Published: `started_at` **absent** (not `null`) when the sender shared none (`PresenceActivitySchemas.ts:78-82`; `PresenceActivitiesValidator.ts:35-37`; `gateway/events.md` activity object). Unknown members of an entry are dropped on input and never published (`presence_activities.erl:73`; test `:16-18`) | **Yes (as wanted):** optional. "Show how long I've been playing" stays | Confirmed, unchanged (`presence_activities.erl`, its tests, `PresenceActivitySchemas.ts` and `PresenceActivitiesValidator.ts` are the same blobs as at `217c77735`; lines as cited) |
| W3 | 1–128 characters; refused → **unchanged**, so clear-then-show | Name: normalised like a custom status text — U+202E and form feed removed, then trimmed — and then **1–128 UTF-16 code units** (`PresenceActivitySchemas.ts:22,42`; `packages/schema/src/primitives/SchemaPrimitives.ts:14-21,165` counts JS `.length`; `gateway/commands.md:182`), and scanned by the content moderation like a profile field; a limited account is refused (`PresenceActivitiesValidator.ts:25-34`). The gateway's own guard is 1–384 bytes (`presence_activities.erl:27,70-71`). The published name is the normalised one. **A refused value clears the session's activities** — a wrong shape in the gateway (`gateway/gateway_handler_dispatch.erl:278-290`, `invalid -> Base#{<<"activities">> => []}`), a refusal or failure of the API's `validate_activities` (`presence/presence_update.erl:75-81`) — and the client is not told; the rest of the op 3 still applies (test `op3_invalid_activities_clear_only_that_field_test`, `:135-145`; `gateway/commands.md:223`). Input equal to the session's last input is a no-op, without a second validation (`presence_update.erl:65-66`; test `:160-168`) | **Yes:** a refusal **clears**. Units are UTF-16 code units, not characters | Confirmed, unchanged. Moved: `SchemaPrimitives.ts:15-22` (normalisation, same code), `:168` (the length check, `.length`); `presence_update.erl:76-82` (refusal clears), `:66-67` (same input is a no-op). The sync's new `stripInvisibles` option is not used by `createStringType` (`:179-185`), so the name's normalisation is as before |
| W4 | not more than 60 s ahead, not older than 7 days; out of range refuses | **Up to 24 h ahead is clamped to the server's now; further ahead, more than 365 days old, negative or not an integer is refused** (`PresenceActivitySchemas.ts:27,29,32-36`; tests `PresenceActivitySchemas.test.ts:63-89`; `gateway/commands.md:184`). Refused → the whole value is refused → cleared (W3) | **Yes:** wider window; a fast clock is clamped, not refused | Confirmed, unchanged (same blobs; `gateway/commands.md:184`) |
| W5 | omitted keeps; `[]`/`null` clear; same in Identify and op 3; at most one entry | op 3: omitted keeps (test `:170-175`; `gateway/commands.md:223`), `null` and `[]` clear (tests `:12-14`, `:129-133`, `:149-158`). Identify: `presence.activities` starts the session's activities; missing, `null` or malformed starts it with none (`session/session_manager_shard_drain.erl:162,272-286`; `session/session_init.erl:240,403-408`; `gateway/commands.md:139,145`), validated by the API after the connect reply (`presence/presence.erl:100,176-182`). **More than one entry is invalid, hence a clear** (`presence_activities.erl:46`; test `:24-27`). An entry with another non-negative integer `type` is dropped and the rest kept, so `[{type: 2, …}]` clears (`presence_activities.erl:64-65`; test `:20-22`); a negative or non-integer `type`, or no `type`, is invalid (test `:29-46`) | **Yes:** more than one entry clears instead of keeping. Irrelevant to the client, which sends at most one | Confirmed, unchanged. Moved: `session_manager_shard_drain.erl:162,275-289`, `session_init.erl:241,404-409`, `presence.erl:101,177-183` |
| W6 | every presence object; always an array; flattening unknown | One builder for every presence object, always with the key (`presence/presence_payload.erl:13-30`, `build/6`): the presence process's `PRESENCE_UPDATE` and cache (READY, friends, group DMs; `presence/presence_broadcast.erl:185`), the guild's `PRESENCE_UPDATE`, bulk update and member-list rows (`guild/guild_presence.erl:121-124`). Offline notices carry `"activities": []` (`presence/presence_connect.erl:121`, `presence_broadcast_subscriptions.erl`). **Exception: a member-list row of a member whose presence the guild does not hold** is the old `{status: "offline", mobile, afk}` with no `activities` key (`guild/guild_member_list_connected.erl:25-30`, unchanged), and so is the reconcile replay of an unknown presence (`guild/guild_presence_reconcile.erl:193`); the documentation says "treat a missing key as an empty array" (`gateway/events.md:634`). Several sessions: the activities of the session that set them **most recently** among sessions whose own status is online, idle or dnd (`presence_activities.erl:85-104`; tests `:68-86`) | **Slightly:** not always present (offline member-list rows); the reader already treats a missing key as none | Confirmed, unchanged (`presence_payload.erl`, `presence_broadcast.erl`, `guild_presence.erl`, `presence_connect.erl`, `guild_member_list_connected.erl` same blobs). Moved: `guild_presence_reconcile.erl:189` |
| W7 | hidden for invisible, offline, profile-restricted; echo unknown | `[]` when the published status is `offline` or `invisible` or the account is profile-restricted (`presence_activities.erl:108-121`; tests `:94-107`). Own sessions: "A user never receives their own presence, so a session does not see its activities echoed back" (`gateway/events.md:634`; documentation only, not traced in code) | No. The own line never relies on an echo, as designed | Confirmed. **New from the upstream sync, not from the branch:** a change of the account's profile restriction now republishes the presence at once (`presence_update.erl:142-163`), and a presence process started for an account whose settings say invisible now starts invisible (`presence.erl:245`, `presence_status.erl:23`, `session_init.erl:226`). Both only make the hiding prompter; nothing the client reads or sends changes |
| W8 | kept on resume; gone with the session | **Resume:** the session process keeps what its client last sent (`session/session_lifecycle.erl:513,527-531`) and hands it to the presence process on resume (`:492`), which re-validates it (`presence.erl:100`). **Dead connection:** the session shows offline after 5 s and stays resumable for 60 s (`gateway/limits-and-rate-limits.md:13`); while it waits its status is offline, so its activity is not shown (`presence_activities.erl:85-87`; test `:76-82` "Resuming"); it is gone when the session ends. **Node drain / transfer:** the activities travel with the session (`session_lifecycle.erl:614,650`). Never saved (`gateway/commands.md:186`) | No | Confirmed, unchanged (`session_lifecycle.erl:492,513,527-531,614,651`; `gateway/limits-and-rate-limits.md:13`) |
| W9 | 5 op 3 per 20 s; a dropped command changes nothing | Unchanged by the branch: "5 per WebSocket per rolling 20 seconds — the command is dropped" (`gateway/limits-and-rate-limits.md:32`); a dropped command never reaches the parsing above, so nothing stored changes | No | Confirmed, unchanged (`gateway/limits-and-rate-limits.md:32`) |
| W10 | recorded for the devserver | An invisible session keeps its stored activities and contributes none while invisible (`presence_activities.erl:85-104,123-127`; tests `:76-86`); they show again if it becomes visible without sending new ones | No (the client sends `[]` while invisible anyway) | Confirmed, unchanged (same blobs as cited) |

### 1.2 Fixtures

All in `fixtures/gateway/`, with the made-up game "Example Quest" and the fixture users of
`ready.json` (charlie, ada, relay) and the start time `1795285800000` (2026-11-21T18:30:00Z).
The branch has **no recorded JSON** of a presence with activities — its tests build Erlang maps
and TypeScript objects, and its documentation has tables but no example payload — so every
file was **written by hand**, each a copy of the corresponding existing fixture with only the
activity members added, shaped from the committed source. Activity 19 checked each one, member
by member, against the **merged** commit `a654f1286` (the last column; paths as in §1.1, lines
at `a654f1286`) and removed the `ACTIVITIES_GUESSED` list that named them until then. The
merged server still has no recorded payload, and running it is outside what an agent may do
(plan, Global Constraints), so "recorded" is not possible from here: the fixtures are
**hand-written and confirmed against the merged source**, not guessed. The server's own tests
use a real game's name, so no entry was copied from them verbatim; the fixtures keep "Example
Quest".

| File | Shows | What a reader must make of it | Confirmed at `a654f1286` against |
|---|---|---|---|
| `presence_update_activity.json` | `PRESENCE_UPDATE`, ada online, no custom status, one activity with a time | Example Quest since 18:30:00Z | `presence/presence_payload.erl:13-30` (`build/6`: exactly `user`, `status`, `mobile`, `afk`, `custom_status`, `activities`, the key always there); the entry as `presence_activities.erl:69-83` keeps it; `PresenceActivitySchemas.ts:74-84`; `guild_id` added by the guild's dispatch as in today's `presence_update.json` |
| `presence_update_activity_and_custom_status.json` | ada dnd, custom status "heads down", an activity **without** `started_at` | both; the activity has no time | as above; `started_at` **absent** (not `null`) when none: `presence_activities.erl:74-76`, test `started_at_is_optional_test` (`presence_activities_tests.erl:48-53`), `PresenceActivitySchemas.ts:78-82`, `gateway/events.md:642` |
| `presence_update_activity_unknown.json` | an entry of `type` 2 with an extra member, then a `type` 0 entry with extra members (`details`, `assets`, `party: null`), then a second `type` 0 entry | Example Quest with its time: the unknown type skipped, the extra members ignored, the second entry dropped. **This server never publishes this** (it drops other types, unknown members and second entries, W2, W5); it stands for a newer server, for the lenient reader | deliberately **not** this server's output: `presence_activities.erl:46,64-65,73` (one entry, other types dropped, unknown members not kept). Kept as a newer server's, for the lenient reader; `gateway/events.md:634` ("treat a missing key as an empty array") and spec §5.1 |
| `ready_presences_activities.json` | `ready.json` with ada's presence carrying an activity without a time, and `gateway_features: ["presence_activities"]` | the store gets ada's activity; the READY flag is true | `session/session_ready_dispatch.erl:154,159-161` (`gateway_features` at the top of READY's `d`), `gateway/events.md:150`; the presence as `presence_payload.erl:13-30` via the presence cache (`presence/presence_broadcast.erl:185`) |
| `member_list_update_activities.json` | `guild_member_list_update.json` with charlie `activities: []`, ada with an activity and a time, and relay's offline row **without** the key (as `guild_member_list_connected.erl:25-30`) | charlie none, ada Example Quest, relay none | rows with a known presence from `presence_payload.erl:13-30` (`guild/guild_presence.erl:121-124`); relay's row of a member with no known presence is `guild/guild_member_list_connected.erl:25-30`, unchanged, without the key |
| `op3_presence_activity.json` | the op 3 Flaxative sends with a game: today's four members plus `activities` with one entry with its time | — | accepted as is: `gateway/gateway_handler_dispatch.erl:278-290`, `presence_activities.erl:43-83`; `gateway/commands.md:219-223`, activity object `:168-186` |
| `op3_presence_no_activity.json` | the same with `"activities": []` | — | `[]` clears: `presence_activities.erl:43-46`, tests `:12-14`; `gateway/commands.md:223` |
| `well_known_presence_activities.json` | `fixtures/rest/well_known.json` with `features.presence_activities: true` | the discovery flag is true | `features.presence_activities: true`: `fluxer_api/src/api/instance/InstanceController.ts:139`, `packages/schema/src/domains/instance/InstanceSchemas.ts:270`, `http-api/instance.mdx:158` |
| `ready_activity.json` (Activity 10, for the devserver's `activity` scenario) | `voice_ready.json` with a presence with activities for every member of "Forked" and ada's in `presences`, and `gateway_features` | ada Example Quest with a time, two others with and without a time, one with none; relay's entry of `type` 2 with extra members reads as none | as `ready_presences_activities.json`; relay's entry is deliberately **not** this server's output (`presence_activities.erl:64-65,73`), as in `presence_update_activity_unknown.json` |

### 1.3 What changes in Tasks 4, 6, 10 and 13

The plan's fallbacks apply as written: "made optional → as spec §5.1", "clears instead → one
frame", "flag in READY instead of discovery → Task 4's accessor and Task 6's storage move".
The branch differs from the spec in W1–W6, so these tasks follow the branch:

- **Task 4** (`fluxer-proto`):
  - `ACTIVITY_NAME_LIMIT = 128` counts **UTF-16 code units** (`str::encode_utf16().count()`), not
    `char`s; `Activity::playing` and the reader cut on a `char` boundary so that the result,
    ellipsis included, is at most 128 code units. Trimming before the cut stays; also remove
    U+202E and U+000C before trimming, as the server does, so that the client's own line
    shows what others see.
  - `ACTIVITY_MAX_AGE` becomes **364 days** (one day of margin under the server's 365), not six
    days: within it the time is sent; beyond it the entry is sent without `started_at`, since a
    start older than 365 days would make the server refuse — and clear — the whole entry.
  - `WellKnown::presence_activities()` stays as planned (discovery, `== true`). In addition,
    `Ready` gains `gateway_features: Vec<String>` (`#[serde(default)]`, read leniently:
    anything that is not an array of strings is empty) with an accessor
    `Ready::presence_activities(&self) -> bool` (the list contains `"presence_activities"`).
  - The readers and writers otherwise stand: integer milliseconds out, `started_at` left out
    when `None`, a missing `activities` key reads as none (W6's offline rows).
- **Task 6** (`fluxer-core`):
  - **W3, one frame:** a different game replacing the shown one is a single paced frame with
    the new game, not a clear followed by a show, because a refused value now clears on the
    server. The test `replacing_game_follows_the_w3_rule` asserts the single frame; removal
    stays immediate and showing stays paced 15 s apart.
  - **W1, the capability:** `session.presence_activities` is set from discovery (as planned,
    so Identify's presence carries the key on an upgraded instance) and is then **replaced on
    every READY** by `Ready::presence_activities()`; a READY without the list (an old gateway)
    makes it false. A change caused by READY is an ordinary frame change, so at most one op 3
    follows READY. Logout clears it as planned. Consequence for spec §5.3: an upgrade or a
    rollback while the client runs is noticed at the next connection, not the next start.
  - **W4:** a time older than `ACTIVITY_MAX_AGE` (now 364 days) is left out, as planned with the
    new value; a start in the viewer's future still reads as "now".
- **Task 10** (`fluxer-devserver`) imitates §1.4.
- **Task 13** (`fluxer-ui`): no string changes. "Show how long I've been playing" is built
  (W2). The "this server does not support game activity" state follows the capability as
  Task 6 now sets it, so it can change on reconnect; nothing else.
- **Task 19**: compare against the merged commit; if it is `217c77735` or a descendant that
  does not touch the files cited above, the note and the removal of `ACTIVITIES_GUESSED` are
  all that is left. (Done in §1.5: the merged commit is a rebase with the same patch, and
  that is what was left.)

### 1.4 What the devserver must imitate (Task 10)

- **Capability:** with the scenario option on, `features.presence_activities: true` in the
  discovery document **and** `gateway_features: ["presence_activities"]` in READY; with it off,
  neither (an unmodified server: the `activities` key is ignored on input and never published).
- **Input**, in Identify's `presence` and in op 3, per session:
  - key omitted: keep; `null` or `[]`: clear;
  - entries of a non-negative integer `type` other than 0 are dropped, the rest kept (an array
    of only such entries clears);
  - **invalid → clear** (not "keep"): not an array and not `null`; more than one entry; an entry
    that is not an object, has no integer `type` ≥ 0, no string `name`, a `name` that is empty
    or longer than 128 UTF-16 code units after removing U+202E and form feeds and trimming, or
    a `started_at` that is not a non-negative integer;
  - `started_at` optional (absent or `null` = none); more than 24 h after the scenario clock or
    more than 365 days before it → invalid → clear; up to 24 h ahead → set to the scenario clock;
  - the stored name is the normalised one; unknown members of an entry are not stored;
  - the same input as the session's last input changes nothing and publishes nothing;
  - the rest of the op 3 applies whatever happens to `activities`; nothing is answered.
- **Publishing:** `activities` in every presence object (`PRESENCE_UPDATE`, READY's and
  `GUILD_CREATE`'s presences, the bulk update, member-list rows), always an array, with at
  most one entry `{type, name, started_at?}` (`started_at` absent, not `null`, when none);
  `[]` when the user shows as offline or invisible. Member-list rows for members with no
  presence keep today's offline row **without** the key.
- **Flattening:** among the user's sessions whose own status is online, idle or dnd, the
  activities of the session that **set its activities most recently** (a counter per user,
  bumped on every accepted or refused change); invisible sessions keep theirs but contribute
  none.
- **Lifetime:** kept across a resume; gone when the session ends; never saved. A session's
  own presence is not sent back to it.
- **Rate limit:** unchanged; the sixth op 3 within 20 s is dropped and changes nothing.

### 1.5 Re-checked at the merged commit (Activity 19, #1125)

Read on 2026-11-21, read only. The fork's pull request 9 ("Presence: per-session \"playing\"
activities") was merged into its `main` as **`a654f1286`**, parents `0d90b93d2` (the
2026-11-20 upstream sync) and `b41d06230` (the branch's head). How it was read, without
writing in `~/src/fluxer-activities` (no fetch, `GIT_OPTIONAL_LOCKS=0`): the merge's existence,
parents and the blob of each of the 34 files the branch touches were read through the Forgejo
API (`GET`, read only); all 34 blobs at `a654f1286` are identical to those at `b41d06230`, which
the local clone already holds, so `git show b41d06230:<path>` shows the merged files. Nothing
was built or run there, and the live instance was not contacted.

- **The branch was rebased, not changed.** `b41d06230` is `217c77735` replayed onto
  `0d90b93d2`. The two commits' own patches, compared without line numbers, differ in one
  context line only (a map in `session/session_lifecycle.erl` where upstream added a
  `guild_ids` key before the branch's `activities` key). No rule, shape, constant or test of
  the feature changed: `presence_activities.erl`, `presence_payload.erl`,
  `gateway_handler_dispatch.erl`, `PresenceActivitySchemas.ts` (and its test),
  `PresenceActivitiesValidator.ts` and `presence_activities_tests.erl` are the same blobs.
- **What the upstream sync changed in the cited files** (not the feature): line numbers in
  the files listed in §1.1's last column; wording of unrelated documentation rows; the
  string helpers' new `stripInvisibles` option, which the name's normalisation does not use;
  and two presence changes that only make hiding prompter (W7): a change of the account's
  profile restriction republishes the presence at once, and a presence started for an
  account set to invisible starts invisible.
- **Verdict per item:** W1–W10 confirmed at `a654f1286`; no difference from what Activities 4,
  6 and 10 built (the proto reader and writer, the core's frame and capability, the
  devserver's imitation of §1.4). So no crate changes: no failing test could be written,
  because nothing differs. Spec §5.1, §5.5 and §15.1 now cite the merged commit.
- **Fixtures:** none is recorded (the merged server has no recorded payload and may not be
  run here); each was checked member by member (§1.2, last column), none needed a change, and
  `fixtures/gateway/ACTIVITIES_GUESSED` is removed. The fixtures of `fixtures/games/` are a
  different matter (Task 2's `GUESSED` files) and are untouched.
- **Still owed by the owner, unchanged:** the deploy, then Part B of the acceptance checklist
  (plan Task 18; spec §15.2). That is the first time the real gateway's output is seen.

plan and later tasks as *spikes §n*. Each section says what was read or observed, on what, and
what later tasks should build on.

By rule (game activity plan, Global Constraints) no agent lists the owner's processes, windows,
registry or Steam folders, and nothing is run against the session's own X server, compositor or
PipeWire. Every answer below is marked **observed in a private display**, **from source at
file:line** or **not answered**.

## 3. From a game to its window and its sound (Activity 3, #1110)

### 3.0 Verdict

| Question | Answer | How it was established |
|---|---|---|
| X11: window → process id for a client in another pid namespace | **XRes `LocalClientPID` gives the host's id; `_NET_WM_PID` gives the id inside the namespace.** Reliable for every case tried, on Xvfb and under the XWayland of sway and of KWin | observed in a private display |
| PipeWire: the process id a stream carries for a client in another pid namespace | **`application.process.id` is the client's own `getpid()`**: the id inside the namespace. Steam's container (pressure-vessel) shares the host's pid namespace by default, so Steam games of a native Steam carry host ids; **Flatpak** apps (Flatpak Steam's games included) get a new pid namespace and carry ids that do not match | from source at file:line |
| libwebrtc: restore token in, new token out | **Yes at the C++ level** (`ScreenCastPortal::SetRestoreToken` / `RestoreToken`, `RestoreTokenManager`, exported by the prebuilt), **not reachable from Rust**: the vendored `webrtc-sys` bridge exposes only `select_source` | from source at file:line (headers and the prebuilt's symbol table) |
| Windows: what the window list gives for a fullscreen game; process loopback's first build | Every titled top-level window of another process, with its owner's pid and executable name; borderless fullscreen is such a window. Exclusive fullscreen: **not answered** (checklist). Process loopback: **build 20348** | from the existing code and Microsoft's documented minimum |

**Decisions for the plan (its "Spike decisions and fallbacks", Task 3):**

- X11 → the spike **succeeded**: the fallback "fill the id only where the property and XRes
  agree" is not needed, and would in fact drop every container game, since the two never agree
  there. **Task 15 fills a window source's pid from XRes `QueryClientIds` / `LocalClientPID`**
  on the window's id (the id libwebrtc lists is the client's own window, which the client
  created). Recommended: without the X-Resource extension, or when it answers nothing or 0,
  the pid stays `None` (quick share then opens the picker) rather than falling back to
  `_NET_WM_PID`, which is a different process's id on the host whenever the client is
  namespaced.
- PipeWire → the fallback of the plan header **applies, for Flatpak only**: quick share's audio
  rule matches `AppMatch::Pid` for the game's processes first (right for native and Proton
  games of a native Steam), then the game's binary name (`AppMatch::Binary`), then system
  audio. A possible improvement for Task 14, not built here: native-protocol clients also
  carry `pipewire.sec.pid`, the host's id from the socket's peer credentials (§3.2), which
  `routing.rs` does not match on today.
- libwebrtc → the follow-up of spec §16 ("Stream my screen without asking") stays **later**,
  not "not planned": it needs a small shim in `third_party/webrtc-sys` to pass a token in and
  read the new one out, plus storage for it. Which persist mode libwebrtc asks the portal for
  is not answered (§3.3).

### 3.1 X11: `_NET_WM_PID` and XRes (observed)

**What was run.** `crates/fluxer-capture/tests/window_pid_spike.rs`, opt-in
(`FLUXER_SPIKE_TESTS=1`) and refusing to run outside `tools/overlay-private-display.sh`:

```text
FLUXER_SPIKE_TESTS=1 tools/overlay-private-display.sh <kind> -- \
    <the test binary> --exact window_pid_and_xres_per_namespace --nocapture
```

The test starts a copy of itself as the window's owner (an X client that creates and maps a
64×64 window and sets `_NET_WM_PID` to its own `getpid()`, as SDL, GTK, Qt and Wine do), in
three ways: directly; under `unshare --user --map-root-user --pid --fork`; and under
`bwrap --unshare-pid --dev-bind / / --proc /proc` (the pid namespace and private `/proc` that
`flatpak-run.c` gives every app). It then reads the window's `_NET_WM_PID`, asks
`X-Resource` `QueryClientIds` with `LocalClientPID` for the window's client, and finds the
client's id on the host among the test's own descendants (their `task/<pid>/children` files,
then the `NSpid:` line of the one whose innermost id is the one the client reported). No other
process's `/proc` entry is read.

**Results** (2026-11-21; ids are the test's own processes, shown symbolically):

| Display | Wrapper | Id inside | `_NET_WM_PID` | XRes `LocalClientPID` |
|---|---|---|---|---|
| Xvfb (`xvfb`) | none | *P* | *P* | *P* |
| Xvfb | `unshare --pid` | 1 | 1 | host id |
| Xvfb | `bwrap --unshare-pid` | 2 | 2 | host id |
| sway headless, XWayland (`sway`) | none | *P* | *P* | *P* |
| sway, XWayland | `unshare --pid` | 1 | 1 | host id |
| sway, XWayland | `bwrap --unshare-pid` | 2 | 2 | host id |
| KWin nested, XWayland (`kwin`) | none | *P* | *P* | *P* |
| KWin, XWayland | `unshare --pid` | 1 | 1 | host id |
| KWin, XWayland | `bwrap --unshare-pid` | 2 | 2 | host id |

`kwin-x11` did not start on this machine (its library failed to load: a packaging problem of
the distribution, not checked further); `mutter` is not installed. Both: **not checked**.

**Why.** The X server answers `LocalClientPID` from the peer credentials of the client's Unix
socket, which the kernel translates into the server's pid namespace; the property is written
by the client and holds whatever `getpid()` returned inside its namespace.

**What remains unverified.** A real game's window (SDL, Wine/Proton, Unity, Unreal) was not
looked at, by rule; that they set `_NET_WM_PID` at all is from memory and does not matter for
the XRes rule. An X server that itself runs inside another pid namespace (gamescope's nested
XWayland inside a sandbox) would see ids of its own namespace, and a client whose pid is not
visible there would read as 0; that may be the "XRes returns 0 under XWayland" report the spec
cites (§17). Hence the rule above: 0 or nothing means `None`. gamescope was not tried (not
installed; nothing is installed for a spike).

### 3.2 PipeWire: which process id a stream carries (from source)

Read at PipeWire 1.6.0 (the system's version is 1.6.11; the files are unchanged in substance
in the 1.6 series), PulseAudio 17.0, pressure-vessel `main` (steam-runtime-tools
`2881f3680b2dfc4542facbba3f98527db8b31e97`) and Flatpak 1.16.1:

- **`application.process.id` is set by the client.** A native PipeWire client fills it from
  `getpid()` when its properties lack it: `src/pipewire/context.c:90-92` (`fill_properties`).
  A PulseAudio client (most games, and Wine's `winepulse`) does the same through libpulse:
  `src/pulsecore/proplist-util.c:169-173` (`pa_init_proplist`). pipewire-pulse copies the
  client's proplist as it is (`src/modules/module-protocol-pulse/pulse-server.c:1046-1051`,
  `do_set_client_name`) and connects to PipeWire with those properties
  (`pulse-server.c:1061-1062`). Inside a pid namespace, `getpid()` is the id in that
  namespace.
- **`pipewire.sec.pid` is set by the server** from the socket's `SO_PEERCRED`
  (`src/modules/module-protocol-native.c:619-623`), which the kernel translates into the
  daemon's (the host's) pid namespace, and clients cannot set `pipewire.sec.*` keys
  (`src/pipewire/impl-client.c:183-185`). For a **PulseAudio** client, though, the native
  connection is pipewire-pulse's own (`pulse-server.c:1061`), so `pipewire.sec.pid` is
  pipewire-pulse's id; pipewire-pulse reads the game's own peer credentials only for its
  Flatpak check (`src/modules/module-protocol-pulse/server.c:450-451`,
  `utils.c:125-134`) and does not publish them as a property.
- **Flatpak** runs every app with `--unshare-pid` unless the parent shares its pids
  (`common/flatpak-run.c:2281-2282`), so a Flatpak Steam game's `application.process.id` is
  an id of the sandbox.
- **pressure-vessel** (Steam Linux Runtime, which also runs Proton): "If `--unshare-pid` is
  specified, create a new process ID namespace. Note that this is known to interfere with IPC
  between Steam and its games. The default is `--share-pid`." (`pressure-vessel/wrap.1.md:453-459`;
  `PRESSURE_VESSEL_SHARE_PID`, `:1003-1004`). A game of a native (non-Flatpak) Steam carries
  host ids.
- **This tree.** `AppMatch::Pid` becomes `application.process.id` patterns for the pid and its
  descendants (`crates/fluxer-capture/src/pipewire_audio/routing.rs:116-120`);
  `pipewire.sec.pid` is used only when `application.process.id` is missing (`:467-471`), which
  never happens for the clients above.

Not run against any PipeWire (the session's is off limits; a private PipeWire would show only
how the test's own client behaves, which the source already says). **Not answered:** what
`application.process.binary` a Proton game's stream carries (libpulse takes the binary name of
the process, which for Wine may be the loader's rather than the game's); Task 14's
binary-name fallback should be checked by Charles with a Proton game (Task 18's checklist).

### 3.3 libwebrtc and portal restore tokens (from source)

The libwebrtc libwebrtc-sys builds on is LiveKit's prebuilt `webrtc-a545de4`
(`webrtc-sys-build` 0.3.21, `WEBRTC_TAG`), which ships headers and a static library, no `.cc`
files. In it:

- `modules/desktop_capture/linux/wayland/screencast_portal.h:63-73` `PersistMode
  { kDoNotPersist, kTransient, kPersistent }` (the portal's `persist_mode` 0, 1, 2) and
  `:126-129` `SetPersistMode`, `SetRestoreToken(const std::string&)`, `RestoreToken() const`.
- `modules/desktop_capture/linux/wayland/restore_token_manager.h:23-44`: a process-wide map
  from a capturer `SourceId` to a token (`AddToken`, `GetToken`, `GetUnusedId`).
- `modules/desktop_capture/linux/wayland/base_capturer_pipewire.h:88-97`: the capturer hands
  out a generated `SourceId` from `GetSourceList`, and a later `SelectSource` with that id
  restores the session through its token "if we have required version of xdg-desktop-portal";
  `desktop_capturer.h:162-165`: "some capturers with delegated source lists may also support
  selecting a SourceID that is not in the returned source list as a form of restore token".
- All of the above are defined and exported by `libwebrtc.a` (`nm -C`: `T
  webrtc::RestoreTokenManager::{AddToken,GetToken,GetInstance,GetUnusedId}`, `T
  webrtc::ScreenCastPortal::{SetRestoreToken,RestoreToken,SetPersistMode}`).
- The vendored bridge exposes none of it: `third_party/webrtc-sys/include/livekit/desktop_capturer.h:43`
  has `select_source(id)` only, and nothing in `src/desktop_capturer.cpp` mentions a token.

So libwebrtc can take a token in and give the new one out, but only within the process
(`RestoreTokenManager` is memory) unless a shim reads `RestoreTokenManager::GetToken` after a
session and calls `AddToken` before the next one. **Not answered** (no `.cc`): which
`PersistMode` `BaseCapturerPipeWire` asks for; if it is `kTransient`, a token does not survive
a restart of the app and the shim would also have to set `kPersistent`. The follow-up of
spec §16 stays "later" and starts with reading that source at the tag.

### 3.4 Windows (from the code and Microsoft's documentation)

- `crates/fluxer-capture/src/desktop/win.rs:42-76` (`list`): screens, then libwebrtc's window
  source list, each window with its owner's pid from `GetWindowThreadProcessId` (`:79-85`) and
  the executable's name from `QueryFullProcessImageNameW` with
  `PROCESS_QUERY_LIMITED_INFORMATION` (`:86-…`); windows without a title and this process's own
  are left out (`:61-63`). A borderless-fullscreen game is an ordinary titled top-level window
  of the game's process and is listed with its pid, which is what quick share matches (spec
  §10). A game whose window has an empty title is not listed (picker).
- **Exclusive fullscreen**: whether libwebrtc's window capturer (WGC first, then its own
  fallbacks) gets a picture of it is **not answered**; it stays a box in Task 18's checklist,
  as spec §10 says.
- **Process loopback** exists from **Windows build 20348** (`crates/fluxer-capture/src/wasapi/mod.rs:38-40`,
  `PROCESS_LOOPBACK_MIN_BUILD`, Microsoft's documented minimum for
  `AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK`); Windows 10 22H2 is build 19045, so on
  Windows 10 quick share sends system audio, as today; every Windows 11 build (22000 and
  later) has it.

### 3.5 For Charles

Nothing to run for this spike. The open points go to Task 18's checklist: a Flatpak Steam game
and a Proton game streamed with quick share on X11 (does the picture start without the picker,
is the sound the game's only), and an exclusive-fullscreen game on Windows.
# Game activity — spike results (2026-11-21)

One section per spike task of `docs/superpowers/plans/2026-11-21-game-activity.md`:
§1 the wire format (Task 1), §2 what a running game looks like (Task 2), §3 from a game to
its window and its sound (Task 3). Each task writes its own section.

## 2. What a running game looks like (Task 2, #1109)

**Verdict: nothing observed on a machine yet.** No agent may list the owner's processes,
registry or Steam folders, so every answer below is from documentation or secondary sources,
and the fixtures of `fixtures/games/` are **guessed** (each case has a `GUESSED` file).
`crates/fluxer-platform/examples/game_probe.rs` turns them into facts when the owner runs it
(the commands are in the comment on #872, and below). Until then Tasks 8 and 9 are built on
the guessed fixtures — the plan's fallback, non-blocking.

Step 0: Valve's compat-tool interface document (gitlab.steamos.cloud) was tried again on
2026-11-21 and refused the request (bot protection); the Steam Runtime's known-issues page
(GitHub) was read and says nothing about the variables or the launch wrapper. Valve's
developer wiki was not reachable either. The KeyValues shape is therefore from the readers
named in spec §20 (`steamlocate`, `game-detector`, GameFinder; secondary).

| Question (spec §17) | Answer | Status |
|---|---|---|
| Linux: which variables a Steam game's processes carry, native | `SteamAppId` and `SteamGameId` = the app id, set by Steam for the whole launch tree | secondary; guessed in `native` |
| Linux: the same under Proton | as native, plus `STEAM_COMPAT_APP_ID`, `STEAM_COMPAT_DATA_PATH` (`…/compatdata/<id>`); Wine's loader, `wineserver`, Wine's `steam.exe` shim and Proton's `python3` script carry them too | secondary; guessed in `proton` |
| Linux: whether Steam's own helpers carry them | unknown; the fixture assumes the launch wrapper and a crash handler do and Steam's client does not; the ignore list drops them either way. `--why` prints "ignored helpers carrying a Steam id" | guessed; answered by the owner's `--why` |
| Linux: what a non-Steam shortcut carries | `SteamAppId=0` and a 64-bit `SteamGameId` (`(shortcut id << 32) \| 0x02000000`): no manifest, not shown | secondary, unverified; guessed in `shortcut` |
| Linux: the `reaper` line | `…/ubuntu12_32/reaper SteamLaunch AppId=<id> -- <wrapper> -- <game>` | secondary (the format has changed over time); guessed in `native`, `no_environ` |
| Linux: Flatpak Steam's `environ` from the host | unknown (user-namespace rule of the `ptrace` read check); `no_environ` covers "unreadable", `flatpak` covers "readable" | unverified; answered by the owner only if he runs Flatpak Steam |
| Linux: where the library folders are | roots `~/.local/share/Steam`, `~/.steam/steam`, `~/.steam/root`, `~/.var/app/com.valvesoftware.Steam/.local/share/Steam`, `~/snap/steam/common/.local/share/Steam`, plus every `path` of each root's `steamapps/libraryfolders.vdf`; `.steam/*` are usually links to the first and are skipped when their list names a known folder | doc for the first two (Steam's own layout), unverified for Flatpak and Snap |
| `libraryfolders.vdf` shape | `"libraryfolders" { "0" { "path" "…" "label" "" "contentid" "…" "totalsize" "…" "apps" { "<id>" "<size>" } } … }`; older files: `"LibraryFolders" { "TimeNextStatsReport" "…" "1" "<path>" }` — both read | secondary |
| `appmanifest_<id>.acf` shape | `"AppState" { "appid" "<id>" "name" "<name>" "StateFlags" "4" "installdir" "<dir>" "LastOwner" "<SteamID64>" … }`; KeyValues text: quoted keys and values, `\\` `\"` `\n` `\t` escapes, `//` comments, `[$WIN32]`-style conditionals, keys without case | secondary; the probe's reader and its tests |
| Windows: `HKCU\Software\Valve\Steam\RunningAppID` and `Apps\<id>\Running` | believed to exist and change on start and stop; no source at all | from memory only; answered by the owner's `--why` / `--watch` |
| Windows: the process tree under `steam.exe` | the game a child (or grandchild) of `steam.exe`, beside `steamwebhelper.exe` and its children; crash handlers under the game | secondary; guessed in `registry`, `ancestry` |

Decisions for the plan (unchanged until the owner's runs say otherwise):

- Linux: the environment is the first source and the `reaper` line the fallback, per process
  where `environ` gave no id (plan header, Task 2's fallback not triggered).
- Windows: the registry is the first source; the ancestry rule runs when the values are
  absent. A registry that says nothing runs (`RunningAppID` 0) is believed.
- The fixture format (`fixtures/games/README.md`) is what Tasks 7–9 read. Two additions to
  spec §14's list of files: `proc/<pid>/status` (the `Uid:` line, so that "another user" is
  testable without changing file owners) and `proc/stat` (`btime`, for the start time); and
  an `expected.json` per case. Windows: `image_paths` is written by hand only (the probe
  opens no process), so the ancestry fallback's naming stays guessed until Task 9's
  `image_path` runs on the owner's machine (Task 18's checklist).
- The probe also replays its fixtures (`--proc-root`/`--home`/`--uid`,
  `--windows-fixture`), so a received tree can be checked against its `expected.json`
  without running anything on a machine.

What the owner runs (about ten minutes per machine; none blocks the build):

```text
# KDE (Linux), once with a native Steam game running, once with a Proton game running:
cargo run -p fluxer-platform --example game_probe -- --why
cargo run -p fluxer-platform --example game_probe -- --fixture /tmp/game-fixture-native
cargo run -p fluxer-platform --example game_probe -- --watch     # start and quit the game; Ctrl+C
# Windows, with a Steam game running:
cargo run -p fluxer-platform --example game_probe -- --why
cargo run -p fluxer-platform --example game_probe -- --fixture %TEMP%\game-fixture-windows
cargo run -p fluxer-platform --example game_probe -- --watch     # start and quit the game; Ctrl+C
```

| Run | Result | Date |
|---|---|---|
| KDE, native game | not yet | — |
| KDE, Proton game | not yet | — |
| Windows, Steam game | not yet | — |
