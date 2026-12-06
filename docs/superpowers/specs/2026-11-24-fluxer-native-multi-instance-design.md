# Fluxer Native — Multiple instances and accounts design (sub-project 14)

Date: 2026-11-24
Status: written by the orchestrator from a conversation with Charles on 2026-11-24.
**Not yet approved by Charles.** Nothing is planned or built before he approves it. What he
decided is in §2; everything else is the orchestrator's call and is marked as such, with the
ones he is most likely to want to overrule collected in §16.

Issue: #1278. Folds in #1237 ("Multiple accounts", the former sub-project 14).

Inputs: the conversation, a code map of `origin/settings` + PR #1277 (86b5fe823) made on
2026-11-24, the program overview, the Settings design §4.2, `docs/parity/*`.

## 1. Goal

One Flaxative window signed in to several Fluxer instances at the same time. The original
client cannot do this; it is a deliberate addition (§15).

Charles has no second instance today. The feature is wanted so that the client is ready
when there is one, and it has to be testable without one (§12).

The unit is **an account on an instance**. Two instances are two accounts; two logins on
the same instance are also two accounts, and get the same treatment. This is why #1237 is
part of this sub-project.

### Non-goals

- No federation: nothing is shared between instances. A person who has an account on two
  instances is two unrelated users.
- No merged views: no combined DM list, friends page, inbox or search across accounts.
- No second voice call: one call at a time for the whole client (§8).
- No second window. Pop-out windows are sub-project 13.
- No change to any server.
- Collapsing an instance group in the rail, dragging communities between groups (not
  possible) and per-account window themes are out of scope.

### Anti-goals (it has failed if)

- With one account signed in, the main window looks or behaves differently from today.
  The only allowed one-account changes are the three entry points for adding an account
  (§6.3): the Accounts tab in the settings sidebar, "Switch accounts" in the status popout
  and "Accounts ▸" in the tray. Every other existing golden (about 440) must stay
  byte-identical; the plan lists the goldens those three surfaces regenerate.
- A token, a draft, a notification click or an upload ever reaches the wrong instance.
- The nightly that Charles uses every day is affected before he has tested the feature
  (§13).

## 2. Decided by Charles

1. Communities are separated per instance in the left rail.
2. Each instance group starts with its own home button (its DMs and friends). Homes are
   not merged ("layout A").
3. The build approach of §5: today's whole client state becomes "one account" under a thin
   top layer.
4. The work happens on a separate branch that is tested before it is merged.
5. The implementation runs as a workflow.

## 3. Acceptance

Checked on the test build (§13) with the devserver's two instances (§12), and by Charles
with two accounts on `fluxer.forked.io`:

1. With one account: no visible difference from the nightly except the three entry points
   of §6.3; all other existing goldens identical.
2. "Add an account" signs in to a second instance (or a second login on the same one)
   without signing out of the first. Both groups appear in the rail in the order added.
3. A message, mention or DM on the account that is not in front raises its unread badge in
   the rail, the window/tray badge and a desktop notification; clicking the notification
   brings that account to the front at that message.
4. Every screen that exists today works inside each account: channels, DMs, friends,
   search, settings of a community, user settings, profile.
5. Joining a voice channel on account B while in a call on account A leaves A's call first.
   The call panel stays visible whichever account is in front.
6. Signing out of one account removes its group, its token and its cache and nothing of
   the other account. Signing out of the last one shows the login screen as today.
   (Changed by Charles 2026-11-25, §10.2: this is "Remove account"; "Log out" keeps the
   account and its local data, signed out.)
7. One account's instance being down, or its token being rejected, does not disturb the
   others; its group shows the state (§6.4).
8. After a restart every account is signed in again, the same one is in front, and a voice
   call is rejoined on the right account.
9. An install that had one account keeps it, signed in, with its drafts and last channels,
   after the upgrade (§10.4).
10. No test or log shows a token, and a test proves a token is only ever sent to hosts of
    its own instance.

## 4. Today (what the code map found)

- One `fluxer_core::App` holds everything; `App::apply` runs account reducers and machine
  reducers interleaved. Roughly: 25 top-level fields are purely per account, 7 are purely
  machine-wide (`update`, `shell`, `overlay`, `games`, `streamer`, `utc_offset`, `rejoin`),
  and `settings`, `ui`, `voice`, `presence`, `chat`, `switcher`, `keynav` are mixed.
- The UI receives one `Arc<App>` and passes `&App` to views at about 835 places in 185
  files; about 80 of them read machine-wide data through it.
- The runtime's `Executor` has exactly one API client, one gateway link, one token epoch,
  one upload set, one voice runtime.
- `settings.toml` is one global file that also holds account data with no account key
  (drafts, recent searches, last channels, the rejoin intent, per-user volumes). The cache
  is one SQLite file, emptied on logout. The keyring entry is keyed by instance host only.
- `EffectId` and `TimerId` are counted per `App`.
- Notifications, the tray, the badge, deep links, the overlay, the status API, idle and
  game presence all follow "the" `App`. Deep links that name a host are refused.
- The login screen already takes an instance address and the client already discovers an
  instance's endpoints; media URLs already come from the session's endpoints each time.
- The devserver serves one world with one demo user. The screenshot suite builds `App`
  directly from fixtures.

## 5. Architecture

### 5.1 Approaches considered

1. **A state per account under a thin top layer (chosen by Charles).** Existing screens and
   reducers keep working on one account's state; only what must know about several
   accounts changes.
2. One shared state with every id tagged by instance. Touches nearly every map and type;
   two accounts on one instance share ids, so one missed tag is a silent cross-account bug.
3. An embedded full client per instance. Audio devices, overlay, tray, updater and the
   single-instance lock would exist several times and fight.

### 5.2 Core: `Client`, `Machine`, `App`

```
Client
├─ machine: Arc<Machine>          written only by Client
├─ accounts: Vec<Account>         in rail order
│    └─ Account { key: AccountKey, app: App }
├─ front: Option<AccountKey>      the account on screen
└─ adding: Option<App>            the login flow of an account being added (§6.3)
```

- **`App` stays the type the views and selectors take**, and becomes "one account". It
  keeps its per-account fields. Its machine-wide fields move to `Machine`, and `App` gets
  `machine: Arc<Machine>`, a read-only copy that `Client` replaces after every machine
  change. Views that read `app.update`, `app.shell`, `app.overlay`, `app.games`,
  `app.voice.settings`/`devices` and the machine part of `app.settings` read
  `app.machine.…` instead (a mechanical rename, about 80 places); the account part of
  today's `LocalSettings` (§10.1) stays on `App` as its account-local data.
- **Writing machine state.** Only `Client` writes `Machine`. User actions are sorted
  before they reach an account: an action that only concerns the machine (Appearance,
  Voice & Video, keybinds, sidebar width, mute/deafen, devices) is a machine action and
  never enters `App::apply`. Where an account reducer today changes machine state as a side
  effect, `App::apply` returns a *machine request* next to its effects; `Client` applies
  it and hands every account the new `Arc<Machine>`. In the other direction, after a
  machine change `Client` calls a small `App::machine_changed(&old, &new)` on the accounts
  that must react: the call's owner sends the voice state (op 4) for a mute or deafen
  change; every account recomputes its presence for idle and game changes (§9).
- **`Machine`** holds: local settings (the machine part, §10.1), update, shell, overlay,
  games, streamer, utc offset, the clock, window focus, reduced motion, sidebar width, and
  the machine half of voice: devices, voice settings, transmit mode, local mute/deafen,
  input level, and **which account owns the call** (§8).
- **Mixed fields are split** by the classification in §4: `UiState` (selection, drafts,
  revealed-blocked, open settings tab stay per account), `Voice` (states, connection, live,
  calls, streams, soundboard, camera, details stay per account), `presence` (others'
  presences and own status per account; the activity to send is computed from
  `machine.games`), `chat.video`/`chat.media` players (machine), switcher and keynav (per
  account, loading from that account's navigation file).
- **`AccountKey`**: a small opaque local id, made when an account is added, never reused,
  stored in `settings.toml`. It is not the user id (unknown until login succeeds) and never
  leaves the machine. An account's identity for "is this already added?" is
  (instance origin, user id).
- **Events.** `ClientEvent` wraps today's `CoreEvent`:
  `Account(AccountKey, CoreEvent)` for gateway, API, timer, persist, upload and
  user-action events of one account; `Machine(…)` for audio, capture, update, idle, shell,
  overlay, games; `Client(…)` for add / remove / reorder / bring to front. A user action
  from a view goes to the front account unless the view names another (the rail does).
- **`Client::apply`** routes: an account event runs that account's `App::apply`; a machine
  event runs the machine reducers once, then lets every account react where it must (idle
  and game activity become a presence update per account, §9). The reducers that today
  read the whole `App` to aggregate (`badge::follow`, `tray::sync`,
  `notifications::notification_for`, `notif_prefs::follow`) take `&Client`.
- **Effects** leave `Client::apply` as `(Option<AccountKey>, Effect)`. `EffectId` and
  `TimerId` are counted by `Client`, so they are unique across accounts.
- Crate rules are unchanged: all of this is in `fluxer-core`, no I/O.

### 5.3 Runtime

- `Executor` is split into a **machine runtime** (voice, audio, capture, shell, overlay,
  updater, status API, persistence of machine settings, media players) and one
  **account runtime** per account (API client, gateway link and generation, token epoch,
  token swap, sudo token, uploads, URL refresher, the account's cache and files). An
  account effect is executed by its account runtime; removing an account stops and drops
  its runtime.
- The video players' allowed hosts become the union of every account's media hosts; a
  request for one account's media carries only that account's token (acceptance 10).
- All accounts connect in parallel at start; none waits for another.

### 5.4 UI

- The UI receives `Arc<ClientSnapshot>` (`accounts: Vec<(AccountKey, Arc<App>)>`, `front`,
  `adding`, `machine`). The root view hands the front account's `&App` to the existing
  views, unchanged.
- The UI's own `Local` state that is keyed by channel or guild ids (scroll positions and
  the like) is kept per `AccountKey`.
- New views: the grouped rail (§6.1), the add-account flow (§6.3), the account state
  placeholder (§6.4), the Accounts tab (§6.5), labels on the call panel and notifications.

## 6. What the user sees

### 6.1 The rail

With one account the rail is exactly today's. With two or more:

```
┌────┐
│ 🏠 │  home of account 1 (DMs, friends)      ← small label above: "forked.io"
│ d1 │  unread DMs of account 1
│────│
│ C1 │  communities of account 1
│ C2 │
│ ＋ │  create / join a community on account 1
│════│  group divider
│ 🏠 │  home of account 2                     ← label: "other.example"
│ C3 │
│ ＋ │
│════│
│ ⊕  │  add an account
└────┘
```

- A group is: label, home button, that account's unread DMs, divider, its communities in
  that account's own order, its create/join button. Groups are in the order the accounts
  were added; reordering is in the Accounts tab (§6.5).
- **The label** is the instance's host without `www.`; when two accounts are on the same
  instance, each label is the username instead and the host is in the tooltip. (Call: the
  discovery document's instance name is not used, hosts are unambiguous.)
- Clicking anything in a group brings that account to the front, at that place. Each
  account remembers where it was.
- Selection pill, unread dot and mention badge work per item as today. The home button of a
  group that is not in front carries that account's total mention count.
- The user area at the bottom of the channel sidebar shows the front account.
- Colours, sizes and spacing of the new elements come from existing theme tokens (the
  label uses the rail's existing small-caption style; the group divider is the existing
  rail divider at full rail width). Call, since there is no original to clone.

### 6.2 Which account is "in front"

The account whose screens are shown. It changes by clicking in the rail, by a notification
click, a deep link, the Accounts tab, or by the call panel's "go to call". The window title
names the front account's community as today. Keyboard navigation and the quick switcher
work within the front account; the quick switcher additionally lists the other accounts
("Switch to other.example") when there are several. (Call: no cross-account search in the
switcher in this version.)

### 6.3 Adding an account

- With one account there is no new button in the rail (so the one-account window stays
  identical to today's): an account is added from "Add an account" in the Accounts tab,
  the status popout's "Switch accounts" or the tray. From two accounts on, the rail also
  ends with the ⊕ button of §6.1.
- Any of these opens the existing login screen in the content area, with a Back button;
  the rail and the other accounts stay live behind it.
- The instance field is prefilled with the front account's instance.
- Login, TOTP, captcha and the instance checks are the existing flow, run on
  `Client.adding`. On success the account is appended, saved, connected and brought to the
  front. If (instance, user id) is already signed in, nothing is added and that account
  comes to the front.
- Back, or closing the client, discards the half-made login; nothing is stored for it.

### 6.4 An account that is not fine

Other accounts are never affected. Signing in again on a rejected account is accepted
into that account only if it is the same user (same origin and user id). A different user
is treated as adding a new account (or coming to the front if already signed in); the
rejected account and its local data stay as they were. In the affected group:

| State | Rail | Content when in front |
|---|---|---|
| Connecting / reconnecting | group drawn from cache, as today's reconnect | today's reconnect banner |
| Instance unreachable | same, home button shows the existing "offline" mark | today's banner, with the instance host |
| Token rejected (signed out remotely) | only the home button, with a warning mark | the login screen for that instance, username prefilled, plus "Remove this account" |

### 6.5 Settings

- User settings show the front account's account tabs (My Account, Profile, Privacy, …)
  and the machine tabs (Voice & Video, Appearance, Keybinds, …) as today. The header of the
  settings sidebar names the account when there are several.
- New tab **Accounts** (in the first group, after My Account): a row per account (avatar,
  username, instance host, state), with Switch to, Move up/down, Sign out; and "Add an
  account". With one account the tab is still there, with that one row. (Changed by
  Charles 2026-11-25, §10.2: "Sign out" became "Log out", which keeps the account, and
  "Remove account", which deletes it after a confirm.)
- Synced preferences stay per account, as the server stores them. **The window's
  appearance (theme, density, zoom, fonts) never changes when another account comes to
  the front.** How the Themes tab's "This account" rows (`themes-use-desktop-app-theme`)
  map onto that is settled in the plan from Settings spec §6.3, under this constraint.
- Sign out (My Account, tray) signs out the front account only.

## 7. Notifications, badge, tray, links

- A notification carries its `AccountKey`; clicking it brings that account to the front
  and opens the message. With several accounts the notification title is suffixed with the
  group label ("general · other.example").
- Per-account notification settings and mutes apply per account as today; the machine's
  notification preferences apply to all.
- The window badge and tray unread state are the sum over accounts.
- Tray: "Accounts ▸" lists the accounts (brings one to the front) and "Add an account".
  The tray's status choices set the status of **all** accounts (call, §16 Q2). The user
  area's status picker sets the front account's only.
- **Deep links and links to an instance:** a link without a host goes to the front account,
  as today. A link whose host belongs to a signed-in instance (its web app or invite host,
  from that account's endpoints) is no longer refused: it goes to the front account if it
  is on that instance, otherwise to the first account on it. A link to an instance with no
  account opens the add-account flow with the instance prefilled and keeps the link until
  login, as today's logged-out case does. An invite link inside a message is handled the
  same way when its host is another signed-in instance.

## 8. Voice

- One call for the whole client. `Machine` records the owning account; the voice runtime
  takes its tokens and sends its voice states (op 4) through that account only.
- Joining a voice channel or answering a call on another account leaves the current call
  first (voice state null on the old account, then join on the new), with the existing
  move-between-channels feedback. No confirmation dialog (call: it matches moving between
  channels today).
- The call panel at the bottom of the channel sidebar is shown whichever account is in
  front. When the front account is not the owner it carries the owner's group label, and
  clicking the channel name brings the owner to the front.
- Mute, deafen, devices, push-to-talk and voice settings are machine-wide, as now.
  Per-user volumes are per account (the same person on two accounts is two users).
- An incoming DM call rings on any account; the ring names the account when there are
  several.
- The rejoin-after-restart intent records the `AccountKey`. Overlay, status API and stream
  details follow the call's owner, not the front account.

## 9. Presence, idle, game activity

- Own status is per account (each instance has its own).
- Idle is one machine fact, sent to every account.
- The detected game is one machine fact; each account sends it or not according to its own
  activity-privacy setting. An instance that does not accept activities ignores it as
  today.

## 10. Storage and migration

### 10.1 Files

| What | Where | Notes |
|---|---|---|
| Machine settings | `settings.toml` | Loses the account tables; gains `[[accounts]]` (key, instance URL, user id, username and avatar hash for drawing the rail before the first READY, order) and `front` |
| Account-local data | `accounts/<key>/account.toml` in the config dir | everything in today's `LocalSettings` that is keyed by a server id or a stream key: drafts, recent searches, navigation (last channel per community, recent visits, last location), per-user volumes, soundboard favourites and listener mutes, entrance-sound volumes and mutes, stream audio choices; plus `chat.trusted_domains` (trust given while on one instance does not carry to another) |
| Rejoin intent | `settings.toml` | one per machine, now with `account` |
| Cache | `accounts/<key>/cache.sqlite3` in the cache dir | same schema; removing or signing out an account deletes only its file |
| Image cache | unchanged | keyed by full URL, already safe |
| Token | keyring service `flaxative`, user `<[scheme://]host[:port]>#<user id>` (the scheme only when it is not https, #1365: https entries keep their name, `http://h` never shares `h`'s) | one entry per account |

The unkeyed tables (`chat.settings`, `notifications_enabled`, `media`, and the rest) stay
machine settings. `installation_id` stays one per machine. Logs name accounts by `AccountKey` only.

### 10.2 Signing out and removing

Sign out = revoke the session on the server (existing call), delete the keyring entry,
delete `accounts/<key>/` in config and cache, drop the runtime, remove from
`settings.toml`. A token rejected by the server keeps the account and its local data until
the user signs in again or removes it.

> **Changed by Charles 2026-11-25: Log out keeps local data.** "Log out" (My Account, the
> tray, a keybind) does what the released one-account build does: it revokes the session
> and clears the token and the message cache, and the account stays listed, signed out, with
> its record and `accounts/<key>/account.toml` (drafts, per-user volumes, soundboard
> favourites, last channels and the rest of its half), as an account whose token was
> rejected does (§6.4: the same user signing in again gets it all back; another user is a new
> account). Only an explicit removal ("Remove account" in the Accounts tab, "Remove this
> account" on a signed-out account's login screen) is the "Sign out" described above. Why:
> finding 1 of the whole-branch review (#1278, comment 12672). Deviations and strings:
> `docs/parity/multi-instance.md`.

### 10.3 Limits

No hard limit. Designed and tested for up to five accounts; each costs one gateway
connection and one state in memory.

### 10.4 Upgrade from one account

On first start of a build with this feature: the existing account becomes the first entry
of `[[accounts]]`; its tables move from `settings.toml` to its `account.toml`; the cache
file moves; the keyring entry is re-saved under the new name once the user id is known
(from the cache, else after the first READY) and the old entry is deleted only after the
new one reads back. `settings.toml` is copied to `settings.toml.pre-accounts` first. The
move is one-way: an older build started afterwards sees no account and asks to log in.
This only matters once the feature is merged (§13); the test build has its own folders.

## 11. Security and privacy

- A token is sent only to origins (scheme, host and port) of its own account's endpoints.
  Every comparison that decides where a token or an account's data may go is by origin,
  not by host, including the players' allowed media origins. One test per client kind
  (API, gateway, uploads, media, image loader, URL refresher) proves it against the two
  devserver worlds, which differ in host as well as port (`127.0.0.1` and `localhost`).
- No account's data is used to fill another's views; `App` has no access to other
  accounts, only `Client` aggregates (counts and notification text).
- Tokens never appear in logs, fixtures, test output or `Debug` output, as today.
- An instance is untrusted input: a second instance's data must not be able to panic the
  client or affect another account (the existing "server data never panics" rule).

## 12. Testing without a second instance

- **Devserver:** `--devserver` gains a second world: another instance address (its own
  port and discovery document), its own demo user, communities and DMs, and a second login
  on the first world. Sessions are per token. Scenario scripts can target a world.
- **Core tests:** `Client` with two and three `App`s: routing, isolation (an event for A
  never changes B), aggregation, voice ownership, add/remove, every row of §6.4.
- **Screenshots:** the existing scenes are untouched and must stay identical. New scenes,
  in every theme the suite covers: rail with two groups, with three, two accounts on one
  instance (username labels), a group with a rejected token, unread/mention on a group not
  in front, the add-account screen with Back, the Accounts tab, the call panel owned by
  another account, a labelled notification text.
- **Acceptance test:** end to end against the two-world devserver, one test per item of
  §3, plus the upgrade of §10.4 from a recorded one-account config.
- Charles's own check: two logins on `fluxer.forked.io` (acceptance in
  `docs/acceptance/multi-instance.md`, a checklist for him).

## 13. Branch, test build, merge

- **Branch `multi-instance`**, cut from the main line (`textchat`). Task PRs target it.
  It is not a nightly source: nothing from it reaches `textchat`, `settings` or the
  nightly feed until Charles has tested the test build and said to merge.
- **Test build "Flaxative Preview":** built by CI from `multi-instance` on demand and
  after each merged wave. It has its own application id and name, its own config, cache,
  state and log folders (`flaxative-preview`), its own keyring service, its own
  single-instance lock and its own update feed, so it installs and runs next to the daily
  Flaxative and cannot read or change its login or settings. It starts with no account.
  Whether the build system can vary the application id cheaply (Velopack id on Windows,
  AppImage name and desktop file on Linux) is the first plan task; if it cannot, the
  fallback is the same binary started with a `--profile preview` switch that moves every
  folder, the keyring service and the lock.
- **Keeping current:** `textchat` is merged into `multi-instance` after every nightly.
  The conflict hot spots are `app.rs`, `runtime.rs` and `persist.rs`, which phase A1
  restructures; so phase A1 is done first and fast, and while it is open, other work that
  touches those three files is kept small.
- **Merge:** when Charles approves, `multi-instance` merges into the main line as one
  merge; the Preview build and feed are then retired. The §10.4 upgrade runs for nightly
  users on their next update.

## 14. Order of work

Five phases; each ends with the full gate green on Linux and Windows and a Preview build.

- **A1. Split in memory, no behaviour change, nothing on disk changes.** `Machine` out of
  `App`; `Client` with exactly one account; `ClientEvent`; machine actions and machine
  requests; ids counted by `Client`; machine runtime / account runtime. Proof: every
  existing test and golden unchanged, and the files and keyring entry the client reads and
  writes are byte-for-byte what they were.
- **A2. Storage.** The layout of §10.1, the §10.4 upgrade, the keyring naming, still with
  one account. Proof: existing tests and goldens unchanged; the upgrade tests of §12.
- **B. Several accounts.** Two-world devserver; the three one-account entry points of
  §6.3; add / remove / reorder; connect all at
  start; the grouped rail; front account; add-account flow; §6.4 states; Accounts tab;
  per-account UI `Local` state.
- **C. Across accounts.** Notifications and click routing; badge and tray; voice ownership
  and the call panel; rejoin; idle and game activity fan-out; deep links and instance
  links; quick switcher rows; status popout and tray "Accounts".
- **D. Acceptance.** The §3 tests, the security tests of §11, the parity and deviation
  docs, the checklist for Charles, a full review.

The plan turns these into tasks with issues under milestone 14; `fluxer-core` first within
each phase (interfaces first), per the agent contract.

## 15. Deviation from the original

The original has one account per window and an account switcher that reloads the client.
This client keeps every account live in one window and adds the rail groups, the Accounts
tab and the labels of §6–§8. Recorded in `docs/parity/` as deliberate: status popout
"Switch accounts" → opens the Accounts tab; tray "Accounts ▸" → built (§7); the Themes
"This account" rows per §6.5. Everything inside one account stays a clone of the original.

## 16. Calls Charles may want to overrule

None blocks the start; each has the default the spec uses.

- **Q1. Merge phase A1 early?** A1 changes no behaviour and nothing on disk, but rewrites
  the three files every other change touches. Default: it stays on `multi-instance` with
  everything else, as he asked. Alternative: after its own gate and a week on the Preview
  build, merge A1 alone into the main line to stop the conflicts. The storage change (A2)
  and everything visible would still wait for his test either way.
- **Q2. Tray status sets every account's status.** Alternative: only the front account's.
- **Q3. With one account the rail has no "add an account" button** (it appears from two
  accounts on); the second account is added from the Accounts tab, the status popout or
  the tray, which are the only one-account changes. Alternative: always show the ⊕ in the
  rail, which is easier to find but changes every one-account rail.
- **Q4. Quick switcher** stays inside the front account, plus "Switch to …" rows.
  Alternative: search every account's channels and DMs, labelled.
- **Q5. Joining voice on another account** leaves the current call without asking.
- **Q6. Group labels** are hosts (usernames when two accounts share an instance), not an
  instance display name.
- **Q7. Upgrade is one-way** (§10.4); going back to an older build means logging in again.

- **Q8. The upgrade of a real profile is tried before the merge on a copy.** The Preview
  build never reads the daily install, so the §10.4 upgrade would otherwise first meet real
  data on the day of the merge. Default: before the merge, the orchestrator runs the
  upgrade on a copy of Charles's config and cache folders (not the keyring; the token step
  is covered by tests with a fake keyring) and shows him the result. Alternative: a
  one-time "import a copy of my daily profile" in the Preview build.

## 17. Left to the builder

Names of types and modules beyond those above; the exact TOML shapes; how `App` exposes
`machine` (field or accessor); task boundaries inside each phase; the exact pixel layout of
the label and group divider within existing tokens; how scenario scripts address a world.
