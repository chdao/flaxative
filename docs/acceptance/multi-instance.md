# Multiple instances and accounts acceptance (sub-project 14)

The acceptance list of the Multi-instance spec §3
(`docs/superpowers/specs/2026-11-24-fluxer-native-multi-instance-design.md`, items A1–A10) and
its security rules (§11): what the automated suite covers, the checklist only Charles can run on
the Flaxative Preview build with two logins on `fluxer.forked.io`, the calls of spec §16 with
the defaults the build uses, the procedure for trying the upgrade on a copy of his profile
(§16 Q8), and the open issues. Written by Multi-instance 33 of
`docs/superpowers/plans/2026-11-24-fluxer-native-multi-instance.md` (issue #1316; the
sub-project is #1278, folding in #1237). The deviations from the original are
`docs/parity/multi-instance.md`.

**Result: not accepted yet.** Everything an agent can check without an account, a desktop or
Windows is covered by tests against the devserver's two worlds, fakes and temporary
directories. Nothing here ran against `fluxer.forked.io`, a real keyring, a real desktop
(tray, notifications, window) or on Windows. The branch `multi-instance` merges into the main
line only after Charles has run the checklist below and said to merge (spec §13); until then
the daily Flaxative and the nightly feed are untouched.

## What was tested

- **Commit:** `origin/multi-instance` at `ca07ffa9a` (Multi-instance 0–32 and the fix of
  #1400 merged) plus this task's branch.
- **By an agent, without credentials:** `FLUXER_SCREENSHOT_TESTS=1 cargo xtask ci` (fmt,
  clippy, deny, core isolation, parity, tests, screenshot suite) on Linux, green. The Windows
  runner compiles, lints and runs the same suite except the headless UI tests and the
  screenshots (`cfg(not(windows))`, #93); no agent ran anything on Windows by hand.
- **The two worlds** (`fluxer_devserver::DevWorlds`, scenario `multi`, Multi-instance 2): the
  first on `http://127.0.0.1:<port>/` (`demo` as "charlie" and `demo2` as "dora"), the second
  on `http://localhost:<port>/` (`other` as "otto"), so they differ in host and port. The
  second world reuses the first world's guild id and `#general` id under other names
  ("Elsewhere", `#lobby`), so a cross-account leak shows as a wrong name. Every token is made
  up; a token of one world is refused by the other. Each world keeps a `RequestLog` of every
  request it received and whose token it carried (`AuthSeen::{None, Own(user), Foreign,
  Unknown}`).

### The acceptance tests (Multi-instance 32)

`apps/flaxative/tests/multi_instance_acceptance.rs`: the whole client in process (runtime, store,
account links, storage, gateway and REST over loopback) against `DevWorlds`, with
`MemoryTokenStore` for the keyring, `Paths::under(<temp dir>)` for the folders, the scripted
`FakeRoom` for voice and the virtual `NullHost` for sound. No window: the UI items are asserted
on the `ClientSnapshot` and on what the UI makes of it (`rail_model`, `voice_panel::elsewhere`,
`account_label`). One test per item of spec §3:

| Item | Test | What is asserted |
| --- | --- | --- |
| A1 | `acc01_one_account_is_as_before` | One account: one rail group with no label and no add button; the I/O baseline (`apps/flaxative/tests/io_baseline.rs`, `fixtures/io_baseline/`: the files written, `settings.toml` byte for byte, the keyring calls) is unchanged. The golden half is `changed_goldens_are_only_the_allowed_ones` (`crates/flaxative-ui/tests/screenshot_suite.rs`) |
| A2 | `acc02_add_second_instance_and_second_login` | `other` on world 2 through "Add an account", then `demo2` on world 1: three groups in the order added; the first account was never signed out (its gateway generation is unchanged) |
| A3 | `acc03_background_message_badges_notifies_and_click_fronts` | A message on world 2 while account 1 is in front: its group's unread, the badge sum, one `Notify` for key 2 with the suffixed title; the click brings 2 to the front at that message |
| A4 | `acc04_every_screen_works_in_each_account` | For each account: a channel, a DM, friends, search, a community's settings, user settings, a profile; every request went to its own world (`RequestLog`) |
| A5 | `acc05_voice_on_b_leaves_a_first_and_panel_stays` | Joining voice on B while in a call on A leaves A first (op 4 with no channel on A, then the join on B); the call panel stays, labelled, whichever account is in front |
| A6 | `acc06_sign_out_one_removes_only_its_data`, `acc06_sign_out_last_shows_login` | Signing out of one account removes its keyring entry, `accounts/<n>/` in config and cache, its record and its link, nothing of the others; signing out of the last shows the login screen |
| A7 | `acc07_instance_down_or_token_rejected_is_isolated` | World 2 stopped: its group is `Unreachable`, account 1 keeps chatting; world 2 revokes the token: `Rejected`, account 1 untouched |
| A8 | `acc08_restart_restores_accounts_front_and_call` | A restart in a call on account 2: every account signed in again, account 2 in front, the call rejoined on account 2 |
| A9 | `acc09_upgrade_from_recorded_one_account_install` | `fixtures/upgrade/one_account` (a one-account install with made-up values): signed in, with its drafts and last channels; the token under `<host>#<user id>` |
| A10 | `acc10_no_token_anywhere` | The captured log of the whole test binary, the `--record` output, every snapshot's `Debug` and the worlds' request logs contain none of the run's tokens |

### The security tests (Multi-instance 31, spec §11)

`apps/flaxative/tests/token_origins.rs`, on `multi_presigned` (presigned uploads on world 1,
multipart on world 2, so both upload paths run). After a full session of the three accounts
(sign in, `READY`, open a channel, send a message, upload a file, load pictures, play a video
whose URL has expired so the URL refresher runs once), no request on either world carried
another world's token or one nobody handed out, and every token a world saw signs in one of its
own users.

| Test | What it proves |
| --- | --- |
| `token_origin_api` | REST requests carry only their own account's token |
| `token_origin_gateway` | each gateway `IDENTIFY`/`RESUME` reaches only its own world |
| `token_origin_uploads` | multipart and presigned uploads |
| `upload_url_on_another_origin_gets_no_token` | a presigned upload URL on the other world's origin gets the file but no token |
| `token_origin_media` | the video players' requests |
| `token_origin_image_loader` | the platform `ImageCache` sends no `Authorization` at all |
| `token_origin_url_refresher` | the expired attachment's re-signing goes to its own world |
| `redirect_across_origins_drops_the_token` | an API `307` to the other world is refused, not followed (#1400) |
| `same_host_other_port_never_gets_the_token` | `127.0.0.1` on the other world's port is another origin |
| `no_token_in_log_or_record_output` | the log, `--record`, the snapshots' `Debug` and the test's own output have none of the three tokens |

`AuthSeen` reads the `Authorization` header only: a token in a query string, a body or another
header, or one sent to a third origin, would not be seen by these tests (review F8 of #1403).

### The review focus of the plan, pinned

| Risk | Tests |
| --- | --- |
| Colliding ids across accounts | `colliding_ids_stay_apart` (`crates/flaxative-core/tests/client_accounts.rs`), `parked_scroll_is_per_account_with_colliding_channel_ids` (`crates/flaxative-ui/tests/client_view.rs`), `click_on_colliding_channel_opens_the_right_account` (`crates/flaxative-core/tests/notifications_accounts.rs`) |
| A token following a redirect or a server-given URL elsewhere | `redirect_across_origins_drops_the_token`, `upload_url_on_another_origin_gets_no_token` (`token_origins.rs`), `same_host_other_port_is_another_origin` (`apps/flaxative/src/origins.rs`) |
| The upgrade interrupted at any step | `upgrade_resumes_after_a_stop_at_every_step` (`crates/flaxative-platform/tests/upgrade.rs`) |
| Signing in again on a rejected account as another user | `relogin_as_another_user_adds_instead_of_replacing` (`client_accounts.rs`), `rejected_token_on_b_keeps_a_and_its_call` (`apps/flaxative/tests/across_accounts_runtime.rs`) |
| Two calls racing | `join_on_b_while_a_connects_ends_with_one_call_on_b`, `mute_during_owner_change_reaches_only_the_new_owner` (`crates/flaxative-core/tests/one_call.rs`) |
| Phase A1 changed no behaviour | `client_with_one_account_matches_solo_apply` (`crates/flaxative-core/tests/client_machine.rs`): every event sequence of the core tests through `App::apply` and through `Client`, the same effects in the same order |

### Core and runtime tests

`flaxative-core` (`tests/client_*.rs`, `account_machines.rs`, `account_selectors.rs`,
`appearance_account.rs`, `notifications_accounts.rs`, `one_call.rs`, `presence_accounts.rs`):
`Client` with one, two and three accounts: routing, isolation (an event for A never changes
B), add, remove, reorder, front, every state of spec §6.4, aggregation (badge, tray,
notifications), one call, idle and game fan-out, the tray's status for every account, links to
instances, the appearance account. `flaxative-platform` (`tests/account_layout.rs`,
`tests/upgrade.rs`, `tests/tray_menu.rs`): the layout, the upgrade, `rekey_token`, the tray's
"Accounts ▸" on both back ends. `apps/flaxative` (`tests/multi_account_runtime.rs`,
`tests/across_accounts_runtime.rs`, `tests/storage_runtime.rs`): several links connecting in
parallel, the call's account, storage and the keyring wired in.

### The new scenes

Each in Dark and in Light (`light_<name>`; plan decision 17), in
`crates/flaxative-ui/tests/screenshots.rs`, described in `docs/screenshots/README.md`:
`rail_two_accounts`, `rail_three_accounts`, `rail_same_instance_usernames`,
`rail_rejected_token`, `rail_unreachable`, `rail_unread_mention_not_front` (Multi-instance 20);
`rail_collapsed_group` (#1576, a collapsed group);
`add_account_screen`, `account_rejected_login`, `account_unreachable_banner` (21);
`settings_accounts_one`, `settings_accounts_three`, `settings_accounts_rejected`,
`status_popout_switch_accounts` (22); `settings_themes_this_account_first`,
`settings_themes_this_account_other` (23); `call_panel_other_owner`,
`incoming_call_other_account`, `switcher_switch_to_rows` (30). The labelled notification text is
a text assertion, `notification_text_labelled` (`crates/flaxative-core/tests/notifications_accounts.rs`;
plan decision 18). The only existing goldens that changed are the 98 that show the Accounts
tab in the settings navigation or "Switch accounts" in the status popout (Multi-instance 22,
listed in `screenshot_suite.rs`); against `origin/textchat` no other golden is changed.

### What the automated run cannot show

- What the rail with two groups looks like on a real screen at the owner's scale and theme.
- A real desktop notification from the background account, and its click on a real desktop.
- A real call (LiveKit) moved between accounts, and a restart in a real call.
- Two logins on the real instance (its rate limits, captcha, its own `READY`s).
- The OS keyring (Secret Service, Windows Credential Manager) holding several entries.
- Anything on Windows beyond what its runner runs.
- The upgrade on a real profile (see Q8 below).

## Charles's checklist

On the Flaxative Preview build (a CI build of `multi-instance`, `.forgejo/workflows/preview.yaml`,
dispatched by the orchestrator). Use two accounts of your own on `fluxer.forked.io` (two
logins on one instance is the case the spec names for you; a second instance is not needed).
Tick each box; write what differs into the PR or an issue.

### 1. The Preview beside the daily Flaxative

- [ ] Install the Preview beside the daily Flaxative (Linux: the AppImage
      `Flaxative-Preview-…`; Windows: `Flaxative-Preview-<v>-win-x64-Setup.exe`). Both start
      at once, each with its own window.
- [ ] The Preview starts with no account: the login screen.
- [ ] It has its own tray icon and name ("Flaxative Preview": the tray's tooltip and menu,
      and on Windows the executable's name in Task Manager; #1319).
- [ ] Advanced → Updates: it checks its own feed (`update-feed-preview`), not the daily one.
- [ ] Afterwards the daily Flaxative is still signed in, with its settings, drafts and theme
      unchanged.

### 2. Two logins on `fluxer.forked.io`: A2–A9 as steps

- [ ] **A1.** Signed in once: the window looks as the daily build's, except Settings →
      Accounts, "Switch accounts" in the status popout and "Accounts ▸" in the tray. No ⊕ in
      the rail.
- [ ] **A2.** Settings → Accounts → "Add an account" (or "Switch accounts", or the tray's
      "Add an account"): the login screen opens in the content area with "Back" and the
      instance prefilled; the rail stays live. Sign in as the second user: a second group
      appears below the first, each labelled with its username (same instance), the host in
      the tooltip; the first account was not signed out. Back, on another try, stores nothing.
- [ ] **A3.** With account 1 in front, have someone message or mention account 2: account
      2's group shows the unread and mention, the window/tray badge counts it, and a desktop
      notification titled "… · <label>" appears; clicking it brings account 2 to the front at
      that message.
- [ ] **A4.** In each account: channels, DMs, friends, search, a community's settings, user
      settings, a profile. Nothing of one account shows in the other.
- [ ] **A5.** In a voice call on account 1, join a voice channel on account 2: account 1
      leaves first (the move sound, no dialog), account 2 joins. Bring account 1 to the front:
      the call panel stays, with account 2's label; clicking the channel name goes back to
      account 2. Mute and deafen work whichever account is in front.
- [ ] **A6.** (Changed by Charles 2026-11-25: "Log out" keeps the account and its data;
      only a removal deletes them.) With one account, write a draft, turn a user's volume
      down and star a soundboard sound, then My Account → "Log out": the login screen, as
      today, no rail; the instance and your username are there to sign in. Sign in again as
      the same user: the draft, the volume and the favourite are back, the same channel opens.
      Log out again and sign in as another user: two groups appear (the first with the
      warning mark, "Expired" in the Accounts tab); bring the first forward: its login screen
      with "Remove this account".
- [ ] **A6b.** Accounts tab: each signed-in row has "Log out" and "Remove account"; a
      signed-out row only "Remove account". "Log out" of account 2: it stays in the rail with
      the warning mark, account 1 is untouched. "Remove account" of account 2: the confirm
      "Remove <name>" (Cancel does nothing); "Remove": its group goes, account 1 is untouched.
      Sign in again (as in A2). Then remove both: the login screen, as today.
- [ ] **A7.** Revoke account 2's session from the web client (Settings → Devices there):
      account 2's group shows the warning mark, its screen the login form with the username
      and "Remove this account"; account 1 keeps working. Sign in again as the same user:
      accepted into the same group. (The instance being down can only be tried on a second
      instance; the tests cover it.)
- [ ] **A8.** In a call on account 2 with account 2 in front, quit and start again: both
      accounts signed in, account 2 in front, the call rejoined on account 2.
- [ ] **A9.** The upgrade of a real one-account profile: see Q8 below (the Preview never
      reads the daily profile).

### 3. What only Charles can check

- [ ] The rail's look with two groups: the labels, the group divider, the home buttons, the
      mention count on the home button of the group not in front (open question #1386).
- [ ] A real desktop notification from the background account, and its click.
- [ ] Moving a real call between accounts (A5), with the other person hearing you on the right
      account.
- [ ] Restart with a call (A8).
- [ ] The tray's "Accounts ▸": a radio row per account, the front one checked; a click brings
      that account forward and shows the window; "Add an account" opens the add-account
      screen; after "Move up"/"Move down" in the Accounts tab a click still picks the account
      named (KDE Plasma as well as Windows).
- [ ] The tray's "Status ▸" sets the status of both accounts; the user area's picker only the
      front account's (Q2).
- [ ] Themes: with two accounts the window keeps its theme and zoom when the other account
      comes to the front; Settings → Themes shows "This account" as in the goldens
      (`settings_themes_this_account_first`, `settings_themes_this_account_other`); "Move up"
      on the second account makes the window follow its theme.
- [ ] Switching accounts keeps each account's scroll position, and typing right after a switch
      goes to the account on screen.
- [ ] A DM call to the background account rings with "Incoming call · <label>"; Accept answers
      it without first switching.
- [ ] The quick switcher (Ctrl+K) lists "Switch to <label>" for the other account.
- [ ] An invite link to `fluxer.forked.io` pasted in a message of the other account opens on
      the account of that instance.
- [ ] The keyring: Settings of your desktop's keyring (Secret Service / KWallet, or Windows
      Credential Manager) shows one `flaxative-preview` entry per account,
      `fluxer.forked.io#<user id>`.

### Windows

- [ ] The Velopack install beside the daily one: `%LocalAppData%\FlaxativePreview`, its own
      Start-menu and Desktop shortcuts and uninstall entry; Velopack accepts the second
      `packId`.
- [ ] The URL handler `flaxative-preview://` opens the Preview; `fluxer://` and `flaxative://`
      still open the daily build.
- [ ] Its taskbar group and toasts use `Forked.FlaxativePreview`; autostart writes its own Run
      value; the single-instance lock does not collide with the daily build's.
- [ ] Everything the PRs listed for Windows (Multi-instance 0–32), not run by agents:
  - [ ] A normal start, login, sending a message, a password change, a video attachment, the
        updater's first check and quit-to-install behave as in the daily build (12, 13).
  - [ ] A settings change (sidebar width, a draft, a theme) is still there after a restart
        (5); voice devices, push-to-talk, mute and deafen and the microphone test work (6).
  - [ ] The upgrade's cache move into `accounts\1\`, the copy fallback, and `fs::rename`
        over an existing file (8, 15); the keyring entry `fluxer.forked.io#<id>` in Credential
        Manager (15); signing out of an account whose cache was open deletes its folder (15).
  - [ ] Sign-out returns to the login screen and signing in again works (16).
  - [ ] The rail with two accounts looks like the goldens; clicking a non-front group switches
        account and opens the item (20).
  - [ ] Settings → Accounts → "Add an account" opens the add screen, Back returns, a rail
        click leaves it; a revoked second account shows its login with the username and
        "Remove this account" (21); the Accounts tab and "Switch accounts" draw and click as
        on Linux (22).
  - [ ] Joining voice on the second account leaves the first's call; mute and deafen reach the
        call (25); a call on the account not in front keeps working (room events, mute); a
        toast click on the background account's notification brings it forward at the
        message (29); the call panel's label and "go to call", and the DM call card naming
        the account (30).
  - [ ] The `localhost` world's 2 s on the Windows runner (#1380): measure it once on a
        Windows machine.

## Spec §16: the calls and the defaults the build uses

| Call | Default built | Where |
| --- | --- | --- |
| Q1. Merge phase A1 early? | No: A1 stayed on `multi-instance` with everything else | the branch history (Multi-instance 3–13) |
| Q2. Tray status sets every account's status | Yes; the user area's picker sets the front account's only | `Client::tray_status_to_the_others` (Multi-instance 26) |
| Q3. No ⊕ in the rail with one account | Yes: one account is added from the Accounts tab, "Switch accounts" or the tray; the ⊕ appears from two accounts on | `rail_model` (Multi-instance 20) |
| Q4. Quick switcher stays in the front account | Yes, plus a "Switch to {label}" row per other account | `core/switcher.rs` (Multi-instance 30) |
| Q5. Joining voice on another account leaves without asking | Yes, with the move-between-channels sound | `core/client/call.rs` (Multi-instance 25) |
| Q6. Group labels are hosts | Yes, without `www.`; usernames when two accounts share an instance, the host in the tooltip | `core/selectors/accounts.rs` (Multi-instance 17) |
| Q7. The upgrade is one-way | Yes: an older build started afterwards sees no account and asks to log in; `settings.toml.pre-accounts` is kept. When the new build runs again after that, the accounts of before are listed again from their folders, and the older build's account, when it is the same user on the same instance, is merged into the earlier one: the earlier key, with the newer half's settings, the older half's drafts in other channels and the union of trusted domains and mutes; both original files are kept as `account.toml.merged-<key>` and `account.toml.before-merge-<key>` (#1342, review of #1278 F1, review of PR #1412 S2) | `flaxative_platform::upgrade` (Multi-instance 8) |
| Q8. The upgrade of a real profile is tried on a copy before the merge | Yes, by the orchestrator, as below | — |

### Q8: the upgrade on a copy of Charles's profile

Before `multi-instance` is merged, the orchestrator (not the Preview build, which never reads
the daily profile) runs the §10.4 upgrade on a copy and shows Charles the result:

1. With the daily Flaxative closed, copy `~/.config/flaxative` to `<copy>/config` and
   `~/.cache/flaxative` to `<copy>/cache` (on Windows `%APPDATA%\flaxative\config` and
   `%LOCALAPPDATA%\flaxative\cache`, the `ProjectDirs` config and cache folders, not their
   parents), where `<copy>` is a new folder on disk (not `/tmp`). The
   keyring is not copied and not touched: the token step is covered by tests with a fake
   keyring (`rekey_token`, `tests/upgrade.rs`).
2. In a scratch crate outside the repository (or a throwaway test that is not committed) with
   `flaxative-platform` as a path dependency, run
   `flaxative_platform::upgrade::upgrade_if_needed(&flaxative_platform::Paths::under(&copy))`
   and print the `UpgradeOutcome` (`Upgraded { key: 1, user_id }` is expected). Nothing in it
   may build a client, open a network connection or read the keyring.
3. Show Charles: the outcome; `<copy>/config/settings.toml` before
   (`settings.toml.pre-accounts`) and after (the machine's tables, `[[accounts]]` with key 1,
   his instance and user id, `front = 1`, `next_account_key = 2`);
   `<copy>/config/accounts/1/account.toml` (an `[account]` table naming key 1, his instance
   and user id, with `released_token = true`; then his drafts, recent searches, last
   channels, per-user volumes, soundboard favourites); `<copy>/cache/accounts/1/cache.sqlite3`
   in place of `<copy>/cache/cache.sqlite3`; and a second run answering `NothingToDo`.
   Compare every key of the backup with the two new files, by value, here (before step 4):
   each is in `settings.toml` or in `account.toml` with the same value, but `instance_url`,
   which is the account list's now.
4. Also run `flaxative_platform::accounts::load_client(&Paths::under(&copy))` and show that it
   lists account 1 with `released_tokens = {1}`, `relisted` empty, and that it changed no
   file (compare the folder before and after). Then delete `<copy>/config/settings.toml`,
   run `load_client` again and show that account 1 is listed again from its folder (review
   of #1278, F1). The `settings.toml` that run writes is the machine's defaults (the file
   was gone): it is not compared with the backup. The voice settings written only when
   chosen (`noise_suppression`, `stereo_microphone`, `stream_output_device`, `ptt_key`…)
   are then absent and every other value is a default, so a key-by-key comparison of that
   file with the backup shows exactly those keys "lost", as the first rehearsal reported.
5. Delete `<copy>` afterwards: it holds his drafts and messages.

What the daily build does at that first start, beyond the copy: the token moves from the
`fluxer.forked.io` keyring entry to `fluxer.forked.io#<user id>` (only account 1 may read
the first; review of #1278 F2), and an upgrade or a settings file that cannot be read shows a
banner across the top of the window ("Your settings could not be moved to the new account
layout, so changes you make now won't be saved…"), the session then saving nothing but
the login (F4).

There is no tool for this in the repository; the steps above are the whole procedure.

## Open issues

`question` issues: none open for this sub-project. An owner decision is asked in #1386
(labelled `follow-up`); #1342's is made by the review of #1278 (F1: the instance URL is kept
in each `account.toml` and the list is rebuilt).

`follow-up` and `bug` issues of the milestone "Multiple instances and accounts", open at this
task:

| Issue | What | For the checklist |
| --- | --- | --- |
| #1342 | Accounts left unlisted after an older build rewrites `settings.toml`: fixed by the review of #1278 (F1), closed by its PR | Q7 |
| #1379 | Window-wide settings and soundboard drafts follow an account switch | Themes, soundboard |
| #1386 | Which mentions does a non-front group's home button count? (owner decision) | §3 above |
| #1393 | Settings → Accounts shows usernames while streaming privacy hides personal information | streaming privacy |
| #1397 | Keep-awake follows the front account, not the call's account (fixed since: it follows the call's account) | screen share or camera in a call on the background account |
| #1345 | Split the remaining machine reducers out of the account's (retire `MachineRequest::Write`) | none (internal) |
| #1380 | Windows: the `localhost` world's account takes 2.0 s to go live (`multi_account_runtime`) | Windows |

#1359, #1360 and #1365 are closed (fixed on the branch).

Fixed since: #1366 (a login that only fronts an account ends its server session), #1381
(a link kept for an add given up is handed to the account in front, or dropped),
#1387 (a click in the front group right after one in another group lands where it was made),
#1391 (Accessibility → Saturation is the appearance account's).

Known notes of the review of #1278, not filed:

- F8: "Back" pressed while a login is in flight drops the answer: the server's session for
  it is never revoked (a stray session in Settings → Devices on the web, as #1366). No token
  is stored or leaked.
- F9: an account on an http instance logs in again once after the update (its keyring entry
  was `host:port`, now `http://host:port`, #1365); https instances keep their entry.
- Second review of PR #1412, N4: after a downgrade, the upgrade's account and an earlier
  account of the same user on the same instance both run until the next start, and share
  that user's keyring entry. Removing either one before the next start clears the entry, so
  the other one has to sign in again once (no token crosses users). The next start merges
  them.
- Second review of PR #1412, N7: a login that lasts the session only leaves its server
  session open when the app quits without logging out (a stray session in Settings → Devices
  on the web; no token is kept anywhere). These are a login after a failed upgrade, one on an
  account added while `settings.toml` could not be read, and one in a second copy of the app
  that does not hold the instance lock.

Known notes of the review of #1455 ("Log out" keeps the account), not filed:

- Note 6, 7: a log-out while offline, or on an account still checking its stored token
  (connecting, or its instance unreachable), clears the token and the cache here but leaves
  the server session open, and nothing records it for a later revoke (a stray session in
  Settings → Devices on the web). The released build does the same.
- Note 9: a deliberate log-out and a refused token look the same: the warning mark in the
  rail and "Expired" in the Accounts tab (nothing stored tells them apart after a restart);
  only the login screen differs (no "Your session has expired" after a deliberate one).
- Note 9: after "Log out" the record keeps the user's id, username and avatar hash in
  `settings.toml` (the released build kept no record of who was signed in), until "Remove
  account". With one account nothing shows it on screen.
- Note 4: the command line's instance (`--instance`, `FLUXER_INSTANCE`) on a one-account
  install that logged out, naming another origin, opens "Add an account" on it (the signed-out
  account stays listed behind it, "Back" returns to it), instead of switching that login
  screen's instance: the signed-out record names its user, so #1408's exception for a login
  screen without a user does not apply. A login there is a second account either way. Pinned
  by `start_on_with_a_logged_out_record_adds_an_account_on_another_instance`
  (`crates/flaxative-core/tests/client_accounts.rs`).

| #1362, #1363 | Flaky proptests (`presence_activity`, `overlay_content`) | none |

The review of this task (the PR of Multi-instance 33) adds its findings as PR comments and
files anything deferred as a `follow-up` issue linked there.
