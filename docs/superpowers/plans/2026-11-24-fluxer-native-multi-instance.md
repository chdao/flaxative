# Fluxer Native Multiple Instances and Accounts Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** One Flaxative window signed in to several Fluxer accounts at once (accounts on different instances, or several logins on one instance), each account a full copy of today's client in its own rail group, with one call, one badge and one tray for the whole client, without changing anything a one-account user sees except three entry points (Sub-project 14, "Multiple instances and accounts"; issue #1278, folds in #1237).

**Architecture:** Today's `fluxer_core::App` becomes "one account". Its machine-wide fields move to a new `Machine` that `App` reads through `app.machine: Arc<Machine>`. A new `Client` owns `Arc<Machine>`, the accounts (each `Account { key: AccountKey, app: Arc<App> }`), the front key and the account being added. `Client::apply(ClientEvent)` routes an event to one account (`App::apply_account`) or to the machine reducers (`machine::reduce`). It applies the *machine requests* that accounts return, tells accounts about machine changes (`App::machine_changed`), aggregates badge, tray and notifications over a `ClientView`, and returns `(Option<AccountKey>, Effect)` pairs. `App::apply` stays as the one-account path ("solo") that every existing test uses. An equivalence test keeps it and `Client` in step. In `apps/fluxer` the `Executor` splits into one `MachineRuntime` and one `AccountLink` per account. `fluxer-platform` gains the per-account layout, the §10.4 upgrade and per-account keyring entries. `fluxer-devserver` gains a second world on `localhost` and per-token sessions. `fluxer-ui` receives `Arc<ClientSnapshot>`, draws the grouped rail, the add-account flow and the Accounts tab, and keeps one-account rendering through the unchanged `fluxer_ui::view(&App, &Local)`.

**Tech Stack:** as before (Rust 1.98.1, iced, tokio, axum devserver, keyring-core). **No new dependency.** If a task finds it needs one, it stops and asks.

**Spec:** `docs/superpowers/specs/2026-11-24-fluxer-native-multi-instance-design.md` (cited as *spec §n*; its acceptance items as *A1–A10*). The Settings spec `2026-11-22-fluxer-native-settings-design.md` §6.3 is cited for the theme rule. The agent contract is `CLAUDE.md`.

## Global Constraints

- Everything in the earlier plans' Global Constraints still applies:
  - The crate rules of `CLAUDE.md`: `fluxer-core` has no I/O, no clock and no randomness; `fluxer-ui` has no I/O path but the sanctioned ones, and this plan adds none.
  - Server data never panics the client.
  - No tokens in the repo, fixtures, logs, `Debug` output or test output.
  - Nothing on Charles's desktop. Every `cargo` command outside `cargo xtask ci` runs under `dbus-run-session` with `FLUXER_GAMES_FORBID=1 FLUXER_OVERLAY_FORBID=1 FLUXER_CAMERA_FORBID=1 FLUXER_KWIN_FORBID=1 FLUXER_NO_DESKTOP_NOTIFICATIONS=1`.
  - Never contact `fluxer.forked.io`.
  - `CARGO_BUILD_JOBS=4`.
- **Anti-goal (spec §1), verbatim:** "With one account signed in, the main window looks or behaves differently from today." The only allowed one-account changes are the Accounts tab in the settings sidebar, "Switch accounts" in the status popout and "Accounts ▸" in the tray. **Every task except 22 states "no existing golden changes"**, and its PR shows `git diff --name-only origin/multi-instance -- fixtures/golden` printing nothing. `UPDATE_GOLDEN=1` is never run outside Task 22. New goldens are added files, not changed ones.
- **"A token, a draft, a notification click or an upload ever reaches the wrong instance"** is a failure (spec §1). Every comparison that decides where a token or an account's data may go uses `url::Url::origin()` equality (scheme, host, port), never the host alone (spec §11).
- **`App` never sees another account.** No `fluxer-core` function that takes `&App` or `&mut App` may take a second `App`, a `Client` or a `ClientView`. Only `Client` and the aggregators in `client/` and `shell/{badge,tray}.rs`, `notifications.rs`, `shell/notif_prefs.rs` read several accounts (spec §11). `Machine` may carry what other accounts are called (labels) and nothing else of them.
- **The window's appearance never changes when another account comes to the front** (spec §6.5).
- **The gate is `FLUXER_SCREENSHOT_TESTS=1 cargo xtask ci`**, green locally and on both runners before a PR is labelled. Run it detached and poll its log, one gate per worktree.
- **Branching** (spec §13):
  - The integration branch is `multi-instance`, cut from `origin/textchat` merged with `multi-instance-plan`.
  - Task branches are `multi-instance-<N>-<slug>`, cut from `origin/multi-instance`. Worktrees go in `~/src/fluxer-native-wt/mi-<N>`, review worktrees in `~/src/fluxer-native-wt/mi-review-<N>`, target dirs in `~/src/fluxer-native-target/mi-<N>` (deleted when the task is merged).
  - PRs target `multi-instance`. Nothing merges from `multi-instance` into `textchat`, `settings`, `main` or the nightly without Charles.
  - `textchat` is merged into `multi-instance` after every nightly, by the orchestrator, as its own merge commit with conflicts resolved in favour of keeping both sides. A conflict in a file of an open A1 task is resolved by that task's agent, not the orchestrator.
  - Never `git stash`. Never merge your own branch.
- **Issues:** label `task`, milestone `Multiple instances and accounts`, title `Multi-instance N: <name>`. Commits carry `Refs #<issue>`. PR title is `Multi-instance N: <name> (#<issue>)` and the body has `Closes #<issue>`. Commit trailer `Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>`.
- **At most three tasks are built at once** (the waves below). A wave starts when the previous one is merged and the gate is green on `multi-instance`. After every merged wave the orchestrator dispatches the Preview workflow of Task 0.
- **Phase A1 is fast and conflicts are kept small** (spec §13). While any A1 task is open, the orchestrator asks main-line work to keep changes to `crates/fluxer-core/src/app.rs`, `apps/fluxer/src/runtime.rs` and `crates/fluxer-core/src/persist.rs` small.
- **Mechanical renames:**
  - A rename task (3, 5, 6) changes test files only by the path renames it lists.
  - Its PR body contains the exact `sed`/`rg --replace` commands it ran. The reviewer re-runs them on the base commit and checks that the test-file diff is exactly their output.
  - No assertion, expected value or test name changes in an A1 task.
- **Registries:** `UserAction`, `ApiRequest`, `ApiResult`, `CoreEvent`, `Effect`, `PersistOp`, `ClientEvent`, `ClientAction`, `MachineRequest`, `SettingsTab` and `TrayAction::ALL` are append-only.
  - Two exceptions, said here once: Task 5 replaces `PersistOp::SaveSettings` by two variants, and Task 14 replaces `PersistResult::Loaded` at the runtime boundary by `ClientEvent::Loaded`.
  - Registration files take short additions only and conflicts in them keep both sides: the `lib.rs`/`mod.rs` files, READMEs, `Cargo.toml`s, `crates/fluxer-core/src/{app.rs,event.rs,effect.rs}` (including `App::machine_changed`'s arms), `crates/fluxer-core/src/client/{mod.rs,event.rs}` (one routing arm or variant per action), `crates/fluxer-ui/src/app.rs` routing arms, `crates/fluxer-ui/tests/{screenshots.rs,screenshot_suite.rs}`, `apps/fluxer/src/runtime.rs` routing arms, `crates/fluxer-devserver/src/http.rs` routes, and `docs/parity/*`.
- **File ownership:** two tasks of one wave never modify the same non-registration file. A conflict anywhere else: stop and ask the orchestrator.
- **One crate per task.** A task that touches more says so in its header with the reason. Its commits go in the order given, the first crate first.
- **Logs** name an account as `account = %key` (the `AccountKey` `Display`, e.g. `a2`), never by username, user id or token.
- **Strings:** the new user-visible strings are the ones in spec §6–§8, word for word: "Add an account", "Switch accounts", "Accounts", "Switch to", "Move up", "Move down", "Sign out", "Remove this account", "Back", "Switch to {label}". Task 33 collects them into `docs/parity/multi-instance.md`.
- **Windows code cannot be run by agents.** It must compile and pass clippy on the Windows runner. The PR lists what Charles must check, and Task 33 collects those lists.

## Decisions made in the plan

The spec leaves these to the plan or the builder (spec §17). Each is final for the tasks below.

1. **The Preview build is a compile-time variant: cargo feature `preview`.** It is not a runtime `--profile` switch.
   - Every identity value is a constant today: `fluxer_platform::{APP_NAME, APP_DISPLAY_NAME, APP_ID, WINDOWS_APP_USER_MODEL_ID}`, `fluxer_ui::app::{TITLE, APP_ID}`, `desktop_entry::{OUR_SCHEME, DESKTOP_FILE}`, `update::http::FEED_BASE`, and xtask's `velopack::{PACK_ID, PACK_TITLE, SHORTCUT_AUMID}` and AppDir names.
   - A `--profile` switch could not change the Velopack id, the install folder, the shortcuts or the AUMID. It would have to be re-passed on every launch path (autostart, URL handler, Velopack restart).
   - The feature switches the constants. The paths, keyring service and single-instance lock follow `APP_NAME`; the lock's scope is the data dir.
   - The Preview's feed is a separate release, `update-feed-preview`. The channel stays `nightly`, so `fluxer_proto::update::Channel` is unchanged (Task 0).
2. **`App::apply(event) -> Vec<Effect>` stays.** It is the one-account path: the account reducers, then the machine reducers on the app's own `Arc::make_mut(&mut self.machine)`, then the aggregators over `ClientView::solo`.
   - Several hundred existing tests and every screenshot builder call it, and they stay unchanged.
   - The runtime never calls it after Task 12. It calls `Client::apply`, which uses `App::apply_account` and `machine::reduce`.
   - `client_with_one_account_matches_solo_apply` (Task 10) replays every event sequence the existing core tests feed `App::apply` through both paths and asserts the same effects in the same order. That test is what proves "only `Client` writes `Machine`" changes no behaviour.
3. **Effect order.** For one account, `Client::apply` produces the effects in exactly the order `App::apply` did before A1; `client_with_one_account_matches_solo_apply` proves it. Inside `App::apply_account` and `machine::reduce` the order of the old interleaved `App::apply` is kept: machine reducers that ran between account reducers run at the same point, through a `MachineStep` hook (Task 10). No existing test's expected order changes.
4. **`Machine` is reached as a public field `pub machine: Arc<Machine>` on `App`.** It is not an accessor. Tests that set machine state write `Arc::make_mut(&mut app.machine).shell.… = …`.
5. **An account being added is an `Account` with its own key.** `Client.adding: Option<Account>`, not `Option<App>`. The key is allocated when adding starts, so the runtime gives the login flow an `AccountLink` like any account's. Back burns the key; keys are never reused.
6. **`Account.app` is `Arc<App>`** (spec §5.2 says `App`), so snapshots stay one `Arc` clone per account, as `Executor` does today.
7. **Video and media players stay per account** (spec §5.2 lists `chat.video`/`chat.media` as machine). Deviation: their state follows one account's messages and view, and only the front account's are open. When an account leaves the front, `App::machine_changed` sees `machine.front` change and closes its players (`chat.video.close_all`, `chat.media.close_all`). The player *volume* (`[media]`) is machine settings as the spec says.
8. **The clock:** `Machine.clock: Clock`. `Client::set_clock(Clock)` sets it and every account's `NotifSettings` clock, so the store's one clock stays one clock.
9. **Forum filters are account-local**, beside the drafts and trusted domains, because they are keyed by channel id (spec §10.1, "everything keyed by a server id").
10. **Keys:** `AccountKey(u32)`, shown as `a<N>`. `settings.toml` stores `next_account_key`; the first account is `1`. The folders are `accounts/<N>/`.
11. **Theme and "This account" (Settings spec §6.3, under spec §6.5's constraint).** The window's appearance comes from **the appearance account**, the first account in rail order.
    - With theme sync on, the theme, density, font size, group spacing and every other synced value that changes how the window draws are that account's synced values. A pick writes to that account's queue, whichever account is in front. With sync off they are `[appearance]`, as today.
    - `Machine.appearance: AppearanceSource` holds the resolved values. Views read it, never `app.user_settings`, for anything drawn.
    - With one account nothing changes. With several, Settings → Themes shows the original's "This account" section for the front account:
      - for the appearance account, the existing "Sync theme across devices" row;
      - for any other account, "Use the desktop app theme for this account", switched on and disabled, with the hint "The window follows {label}.".
    - Moving another account to the top of the list (Accounts tab) makes it the appearance account. That is the only way the window's theme changes with several accounts.
12. **Quick switcher "Switch to" rows and all labels** come from `Machine.accounts: Vec<AccountBrief>` (key, label, health). `Client` keeps it. Choosing a row returns `MachineRequest::BringToFront(key)`.
13. **Tray "Accounts ▸" lands in phase C with the tray** (Task 28). The status popout and the Accounts tab land in B (Task 22). Both are one-account entry points; the spec names them in both B and C.
14. **UI entry points:**
    - `fluxer_ui::view(app: &App, local: &Local)` keeps its signature and draws one account, building its rail with `RailModel::solo`.
    - `fluxer_ui::view_client(snapshot: &ClientSnapshot, local: &Local)` is new and draws the grouped rail.
    - `Runtime::start()` keeps its signature (its `Sender<CoreEvent>` addresses the front account). `Handle::client_events()` and `Handle::client_snapshots()` are added.
15. **Devserver:**
    - The second world is a second `DevServer` bound on `localhost` (the first stays on `127.0.0.1`), held together in a `DevWorlds`. Scripts are addressed through the world's own `DevServer` (`worlds.second.chat_script()`).
    - Sessions become per token, with a second persona `demo2` on the first world.
    - Only the handlers listed in Task 2 learn personas; every other handler answers as the first persona.
    - The second world's fixtures reuse the first world's guild id and one channel id under other names, so a cross-account leak shows as a wrong name.
16. **"Byte-identical" proofs:**
    - Goldens are compared with tolerance, so "unchanged" means no golden file in the diff.
    - `settings.toml` and the list of files written are compared byte for byte.
    - The SQLite cache is compared by content (`get_ready`, `get_messages`), not by its pages.
17. **New scenes** are drawn in Dark and in Light (`light_<name>`). Those are the two themes the suite renders whole screens in; Coal and Dark (legacy) appear only in swatches.
18. **The labelled notification text** (spec §12) is a text assertion in `fluxer-core`, not a golden, because a notification is drawn by the system.

---

## Review Focus

1. **Colliding ids across accounts.** Two accounts on one instance, or two worlds reusing ids, share guild, channel and user snowflakes. An event, a draft, a scroll position or a notification click for one account must never touch the other's state with the same id. Pinned:
   - `colliding_ids_stay_apart` (Task 16)
   - `parked_scroll_is_per_account_with_colliding_channel_ids` (Task 19)
   - `click_on_colliding_channel_opens_the_right_account` (Task 24)
2. **A token following a redirect or a server-given URL to another origin.** This includes an API 3xx to another host or port, an upload URL on another host, and a media URL of the other world. Pinned:
   - `redirect_across_origins_drops_the_token` (Task 31)
   - `upload_url_on_another_origin_gets_no_token` (Task 31)
   - `same_host_other_port_is_another_origin` (Task 18)
3. **The upgrade interrupted at any step** (crash or power cut between copying `settings.toml`, writing `account.toml`, moving the cache, re-saving and deleting the keyring entry). The next start must finish it without losing the token or the drafts. Pinned: `upgrade_resumes_after_a_stop_at_every_step` (Task 8).
4. **Signing in again on a rejected account as a different user.** That must add (or bring forward) that user's account and leave the rejected one and its data untouched. Pinned:
   - `relogin_as_another_user_adds_instead_of_replacing` (Task 16)
   - `rejected_token_on_b_keeps_a_and_its_call` (Task 29)
5. **Two calls racing.** Join on B while A's call is connecting or leaving, or mute pressed while the owner changes. Never two calls, and op 4 only through the owner. Pinned:
   - `join_on_b_while_a_connects_ends_with_one_call_on_b` (Task 25)
   - `mute_during_owner_change_reaches_only_the_new_owner` (Task 25)

## Dependency graph and waves

```text
Task ← depends on            Task ← depends on            Task ← depends on
0    ← —                     12   ← 10, 11                24   ← 16
1    ← —                     13   ← 12                    25   ← 16
2    ← —                     14   ← 7, 13                 26   ← 16
3    ← 1                     15   ← 8, 14                 27   ← 16
4    ← —                     16   ← 15                    28   ← 17
5    ← 3, 4                  17   ← 16                    29   ← 18, 24, 25
6    ← 5                     18   ← 2, 16                 30   ← 20, 24, 25
7    ← 4                     19   ← 13, 17                31   ← 18, 29
8    ← 7                     20   ← 19                    32   ← 21, 22, 23, 26, 27, 28, 29, 30
9    ← 6                     21   ← 19                    33   ← 31, 32
10   ← 9                     22   ← 19
11   ← 9                     23   ← 17, 19
```

No cycle: every dependency is in an earlier wave. 34 tasks, no spike (Task 0 starts with a check, not a spike).

| Wave | Tasks | Phase | What lands |
|---|---|---|---|
| 1 | 0, 1, 2 | P, A1, B | the Preview build; the I/O baseline; the two-world devserver |
| 2 | 3, 4 | A1 | `Machine` with the seven machine fields; the settings halves as types |
| 3 | 5, 7 | A1, A2 | the settings split in use; the per-account file layout |
| 4 | 6, 8 | A1, A2 | voice, UI and clock split; the upgrade and keyring naming |
| 5 | 9 | A1 | `Client` with one account |
| 6 | 10, 11 | A1 | machine reducers out of `App`; aggregators over `ClientView` |
| 7 | 12 | A1 | the runtime drives `Client` |
| 8 | 13 | A1 | machine runtime / account links (**end of A1**) |
| 9 | 14 | A2 | account records and per-account load in core |
| 10 | 15 | A2 | storage, upgrade and keyring wired in (**end of A2**) |
| 11 | 16 | B | add, remove, reorder, front, health |
| 12 | 17, 18, 24 | B, C | selectors; several account links; notifications across accounts |
| 13 | 19, 25, 26 | B, C | the UI gets the client; voice ownership; presence fan-out |
| 14 | 20, 21, 27 | B, C | the grouped rail; add-account and health screens; links |
| 15 | 22, 23, 28 | B, C | Accounts tab and status popout; appearance account; tray and badge |
| 16 | 29, 30 | C | the runtime across accounts; the UI labels (**end of C**) |
| 17 | 31, 32 | D | security tests; acceptance tests |
| 18 | 33 | D | docs, parity, checklist, full review |

Task 0 is the only task of wave 1 that may stay open into wave 2. It shares no file with A1 except one constant line in `crates/fluxer-ui/src/app.rs` (a registration file for this purpose).

## File structure

New in `fluxer-core`:
- `src/machine/mod.rs`: `Machine`, `MachineUi`, `AccountBrief`, `AccountHealth`, `AppearanceSource`
- `src/machine/settings.rs`: `MachineSettings`, `AccountLocal`, `LocalSettings::{split, join}`, `AccountRecord`, `AccountsStored`
- `src/machine/voice.rs`: `MachineVoice`
- `src/machine/scope.rs`: `Scope`, `scope`
- `src/machine/request.rs`: `MachineRequest`
- `src/machine/reduce.rs`: `machine::reduce`, `machine::apply_request`
- `src/client/mod.rs`: `Client`, `Account`
- `src/client/key.rs`: `AccountKey`
- `src/client/event.rs`: `ClientEvent`, `ClientAction`, `ClientLoad`, `LoadedAccount`
- `src/client/view.rs`: `ClientView`, `ClientSnapshot`
- `src/client/accounts.rs`: add, remove, reorder, front, identity
- `src/client/health.rs`: `health`
- `src/selectors/accounts.rs`: labels, Accounts tab rows, switcher rows, settings header

New in `fluxer-platform`:
- `src/accounts.rs`: the layout of spec §10.1
- `src/upgrade.rs`: the §10.4 upgrade
- `src/secrets.rs` gains `TokenStore`, `KeyringStore`, `MemoryTokenStore` and `TokenCall`

New in `apps/fluxer`:
- `src/machine_rt.rs`: `MachineRuntime`
- `src/account_link.rs`: `AccountLink`, one per account. The name avoids the existing `account_rt.rs`, which is the Settings plan's account and security runtime and moves into the link unchanged.
- `src/origins.rs`: `AllowedOrigins`

New in `fluxer-ui`:
- `src/screens/main/rail_model.rs`: `RailModel`, `RailGroup`
- `src/screens/main/add_account.rs`
- `src/screens/main/account_state.rs`: the §6.4 placeholders
- `src/screens/settings/accounts.rs`: the Accounts tab
- `src/account_ui.rs`: `AccountUi`, the per-account part of `Local`

New in `fluxer-devserver`:
- `src/worlds.rs`: `DevWorlds`, `WorldHost`
- `src/personas.rs`: per-token sessions
- `src/request_log.rs`: `RequestLog`, `SeenRequest`, `AuthSeen`

New fixtures:
- `fixtures/io_baseline/`
- `fixtures/worlds/second/`
- `fixtures/rest/{ready_demo2.json,login_ok_demo2.json}`
- `fixtures/scenarios/{multi.toml,multi_second.toml}`
- `fixtures/upgrade/one_account/` (a recorded one-account config and cache dir with made-up values)

---

## Phase P — the test build

### Task 0: Flaxative Preview: a build that lives next to the daily one

**Phase:** P · **Depends on:** — · **Crates:** `fluxer-platform`, `fluxer-ui` (two constants), `apps/fluxer`, `xtask`, `.forgejo/workflows`. Identity constants and the package that carries them cannot land apart. The commits go in that order.

**Goal:** spec §13. A build with application id `flaxative-preview` and display name "Flaxative Preview":
- its own config, cache, state and log folders (`flaxative-preview`);
- its own keyring service `flaxative-preview`;
- its own single-instance lock, URL scheme `flaxative-preview`, Windows AUMID `Forked.FlaxativePreview` and Velopack id `FlaxativePreview`;
- its own feed release `update-feed-preview`.

It starts with no account, built by CI from `multi-instance` on demand, and never published to the nightly feed or release.

**Files:**
- Modify:
  - `crates/fluxer-platform/Cargo.toml` (`[features] preview = []`)
  - `crates/fluxer-platform/src/lib.rs` (`APP_NAME`, `APP_DISPLAY_NAME`, `APP_ID`, `WINDOWS_APP_USER_MODEL_ID` under `cfg(feature = "preview")`)
  - `crates/fluxer-platform/src/desktop_entry/mod.rs` (`OUR_SCHEME`, `DESKTOP_FILE`)
  - `crates/fluxer-platform/src/update/http.rs` (`FEED_BASE`)
  - `crates/fluxer-ui/Cargo.toml` and `crates/fluxer-ui/src/app.rs` (`TITLE`, `APP_ID`)
  - `apps/fluxer/Cargo.toml` (`preview = ["fluxer-platform/preview", "fluxer-ui/preview"]`)
  - `apps/fluxer/src/main.rs` (no legacy migration under `preview`)
  - `xtask/src/package.rs` and `xtask/src/package/velopack.rs` (`--variant {standard,preview}`, which selects the ids, file names, AppDir/lib names and the `.desktop` file, and enables the feature)
  - `xtask/src/main.rs`
  - `xtask/src/test_runner.rs` (the `ci` command adds `cargo check -p fluxer --features preview`)
  - `.forgejo/workflows/ci.yaml` (add `multi-instance` to `push.branches`)
- Create:
  - `packaging/linux/flaxative-preview.desktop`
  - `.forgejo/workflows/preview.yaml` (`workflow_dispatch` with input `ref`, default `multi-instance`; Linux and Windows jobs as `release.yaml`'s, packaging with `--variant preview --channel nightly`; a draft release `preview-<version>`; `feed-swap.sh` against release `update-feed-preview` only)
- Test:
  - `crates/fluxer-platform/tests/preview_identity.rs` (compiled only with the feature)
  - unit tests in `xtask/src/package/velopack.rs`
  - `xtask/tests/preview_workflow.rs`

- [ ] **Step 1: Check.** Read `release.yaml` from top to bottom. Record in the PR every step that names `update-feed`, the `nightly` tag or `releases.nightly.json`, and confirm that `preview.yaml` copies none of them. If Velopack refuses a second `packId` installed beside the first on the Windows runner's dry run (`vpk pack` only; nothing installed), stop and open a `question` issue. The fallback is spec §13's `--profile preview`.
- [ ] **Step 2: Failing tests.**
  - `preview_identity_differs_in_every_constant`: with the feature, each of `APP_NAME`, `APP_DISPLAY_NAME`, `APP_ID`, `WINDOWS_APP_USER_MODEL_ID`, `secrets::SERVICE`, `desktop_entry::OUR_SCHEME`, `desktop_entry::DESKTOP_FILE` and `update::http::FEED_BASE` differs from the standard value. The standard values are copied as literals into the test.
  - `preview_paths_are_their_own`: `Paths::new(APP_NAME).config_dir` ends in `flaxative-preview`.
  - `preview_pack_args_use_preview_ids`: `vpk_pack_args` for `Variant::Preview` contains `--packId FlaxativePreview`, `--packTitle "Flaxative Preview"` and `--aumid Forked.FlaxativePreview`.
  - `standard_pack_args_unchanged`: the existing argument list, compared exactly.
  - `preview_workflow_never_touches_the_nightly_feed`: parses `.forgejo/workflows/preview.yaml` as text. No line contains `update-feed/`, `update-feed"` or `releases.nightly.json`; no `tag` or `release` other than `preview-` and `update-feed-preview` appears; the only trigger is `workflow_dispatch`.
  - `ui_and_platform_ids_agree`: the existing cross-check, under both variants.
- [ ] **Step 3: Implement** the feature, `Variant` and the workflow. Without the feature nothing changes: no existing golden changes, and the standard package's `check_output` is unchanged.
- [ ] **Step 4: Verify.** Run `cargo test -p fluxer-platform --features preview --test preview_identity`, `cargo test -p xtask`, then `FLUXER_SCREENSHOT_TESTS=1 cargo xtask ci`. Then dispatch `preview.yaml` once on this task's branch with `ref` set to it, and link the two artefacts in the PR. Never dispatch `release.yaml`.
- [ ] **Step 5: Commit** `build: the Flaxative Preview variant`.

**Must not:** add `multi-instance` to `ci.yaml`'s `release` job; change `Channel`; let the standard build's behaviour or file names change.

---

## Phase A1 — split in memory; no behaviour change; nothing on disk changes

Proof standard for every A1 task:
- every existing test passes with its assertions unchanged (renames only, per Global Constraints);
- no golden is in the diff;
- `io_baseline_is_unchanged` (Task 1) passes without its fixture changing.

### Task 1: The I/O baseline: what the client writes and asks the keyring

**Phase:** A1 · **Depends on:** — · **Crates:** `fluxer-platform` (the `TokenStore` port), then `apps/fluxer` (its injection and the test). The test needs the port, and the port has no other user yet.

**Goal:** a test that pins, before anything moves:
- the bytes of `settings.toml` after a scripted session;
- the list of files the client creates;
- the cache's content;
- the keyring calls (entry names only, never values).

**Files:**
- Modify:
  - `crates/fluxer-platform/src/secrets.rs`:
    - `pub trait TokenStore: Send + Sync` with `fn load(&self, user: &str) -> Result<Option<SecretString>, SecretsError>`, `fn save(&self, user: &str, token: &SecretString) -> Result<(), SecretsError>` and `fn clear(&self, user: &str) -> Result<(), SecretsError>`;
    - `pub struct KeyringStore`: the OS keyring with today's service and legacy migration;
    - `pub struct MemoryTokenStore` with `new() -> Self`, `insert(&self, user: &str, token: SecretString)` and `calls(&self) -> Vec<TokenCall>`;
    - `#[derive(Clone, Debug, PartialEq, Eq)] pub enum TokenCall { Load(String), Save(String), Clear(String) }`.
    - `Secrets` keeps its API and is built on `KeyringStore`.
  - `apps/fluxer/src/runtime.rs`: `Runtime::with_token_store(self, store: Arc<dyn TokenStore>) -> Self`; `Runtime::with_clock(self, clock: fluxer_core::notif_settings::Clock) -> Self` (sends it to the store at start), only if no existing hook reaches the runtime; `Persistence` uses the store.
- Create:
  - `apps/fluxer/tests/io_baseline.rs`
  - `fixtures/io_baseline/{settings_seed.toml,settings_after_session.toml,settings_after_logout.toml,files_after_session.txt,files_after_logout.txt,keyring_calls.txt,cache_after_session.txt}`
- Test: `apps/fluxer/tests/io_baseline.rs`, `crates/fluxer-platform/src/secrets.rs` (unit)

- [ ] **Step 1: Failing tests.**
  - `memory_store_records_names_never_values` (unit): the `TokenCall` `Debug` contains no token text.
  - `io_baseline_is_unchanged`. Setup:
    - `Paths::under(tempdir)` with `settings_seed.toml` (fixed installation id and status token) copied in;
    - `MemoryTokenStore` and `Clock::Fixed`;
    - the devserver `basic` scenario through `with_devserver_fixtures`.

    Script:
    1. log in as `demo`;
    2. wait for the live `READY`;
    3. select the fixture's first text channel;
    4. type a draft and wait 500 ms;
    5. drag the sidebar to 300;
    6. toggle self mute;
    7. set a user volume of 150 on the fixture's second user;
    8. change `VoiceSettingChange::OutputVolume(80)`;
    9. quit;
    10. start a second runtime on the same paths and wait for the restored `READY`;
    11. log out;
    12. quit.

    Assertions:
    - `settings.toml` equals `settings_after_session.toml` (after step 9) and `settings_after_logout.toml` (after step 12), byte for byte;
    - the sorted relative paths under the config, cache and data dirs equal the two `files_*.txt`;
    - `MemoryTokenStore::calls()` equals `keyring_calls.txt` (one `Debug` line per call);
    - `Cache::open(paths).get_ready()` guild ids and `get_messages` ids per channel, printed one per line, equal `cache_after_session.txt`.
- [ ] **Step 2:** generate the expected files **from the current code** (`IO_BASELINE_RECORD=1` writes them; the test fails when the variable is set, so it is never left on in CI). Commit them. They are the A1 contract and change in no A1 task.
- [ ] **Step 3: Verify.** `cargo test -p fluxer --test io_baseline` passes twice in a row; then the gate.
- [ ] **Step 4: Commit** `test: pin what the client writes and asks the keyring`.

**No existing golden changes.**

### Task 2: `fluxer-devserver` two worlds, per-token sessions, a second login

**Phase:** B (early; nothing depends on A1) · **Depends on:** —

**Goal:** spec §12:
- a second world on its own address (host `localhost`, own port, own discovery document), with its own demo user, communities and DMs;
- a second persona `demo2` on the first world;
- sessions per token;
- a request log that says which token reached which world.

**Files:**
- Create:
  - `crates/fluxer-devserver/src/worlds.rs`
  - `crates/fluxer-devserver/src/personas.rs`
  - `crates/fluxer-devserver/src/request_log.rs`
  - `fixtures/worlds/second/{well_known.json,login_ok.json,ready.json,messages/*.json}`. The second world's guild reuses the first world's first guild id and its first text channel id, named "Elsewhere" and "lobby". The demo user `other` has its own id. One DM.
  - `fixtures/rest/{login_ok_demo2.json,ready_demo2.json}`. `demo2` is a member of the first world's first guild and has a DM with `demo`. All tokens are visibly made up (`flx_FIXTURE…DEMO2`).
  - `fixtures/scenarios/{multi.toml,multi_second.toml}`
- Modify:
  - `src/lib.rs`: `pub enum WorldHost { Loopback, Localhost }`, binding `127.0.0.1` and `localhost` (resolved to `127.0.0.1`; the URL keeps the name). `DevServer::try_spawn_on(fixtures_dir: &Path, scenario: &str, host: WorldHost) -> Result<DevServer, Error>`. `DevServer::spawn_on(…) -> DevServer`. `DevServer::request_log(&self) -> RequestLog`. `pub const SECOND_LOGIN: &str = "demo2"` and `pub const OTHER_LOGIN: &str = "other"` (password `DEMO_PASSWORD`). `try_spawn` stays `try_spawn_on(…, WorldHost::Loopback)`.
  - `src/worlds.rs`: `pub struct DevWorlds { pub first: DevServer, pub second: DevServer }`; `DevWorlds::spawn(fixtures_dir: &Path, scenario: &str) -> DevWorlds`. The scenario's new `[worlds] second = "<scenario>"` names the second world's scenario. Both servers share one `TokenRegistry`, so each log can tell a foreign token.
  - `src/request_log.rs`: `#[derive(Clone, Debug, PartialEq, Eq)] pub struct SeenRequest { pub path: String, pub auth: AuthSeen }`; `pub enum AuthSeen { None, Own(Snowflake), Foreign, Unknown }`; `RequestLog::entries(&self) -> Vec<SeenRequest>`; `RequestLog::clear(&self)`. Gateway `IDENTIFY`/`RESUME` are logged as path `/gateway`. Tokens are never stored in the log.
  - `src/scenario.rs`: the `worlds` key (`deny_unknown_fields` kept); persona fixtures.
  - `src/account.rs`: `AccountState` becomes `sessions: BTreeMap<String, PersonaId>`.
  - `src/http.rs` and `src/gateway.rs`: `authorize` and `identify` resolve the persona. The persona-aware handlers are login, TOTP login, logout, `users/@me`, `users/@me/settings`, `users/@me/channels`, channel messages (list, send), typing, acks, the gateway `READY`, and dispatch fan-out to every session of the world. Every other handler answers as the first persona, unchanged.
  - README
- Test: `crates/fluxer-devserver/tests/worlds.rs`

- [ ] **Step 1: Failing tests.**
  - `two_worlds_have_different_origins`: the hosts are `127.0.0.1` and `localhost`, and the ports differ.
  - `each_discovery_points_at_its_own_world`: every `endpoints.*` origin equals its world's origin.
  - `logins_give_distinct_tokens_and_users`: `demo`, `demo2` and `other`.
  - `token_of_one_world_is_refused_by_the_other`: HTTP 401, and the gateway closes with 4004.
  - `request_log_marks_foreign_tokens`.
  - `ready_is_per_persona`.
  - `message_sent_by_demo2_reaches_demo_on_the_gateway`.
  - `logout_ends_only_that_session`.
  - `second_world_reuses_first_guild_id_under_another_name`.
  - `existing_scenarios_unchanged`: every existing scenario's `READY` and `login` answers are byte-identical to before (compared against `git show` of the fixtures).
- [ ] **Step 2–4:** implement → PASS (`cargo test -p fluxer-devserver`) → gate.
- [ ] **Step 5: Commit** `feat(devserver): two worlds and per-token sessions`.

**Must not:** change an existing handler's answer for the `demo` persona. **No existing golden changes.**

### Task 3: `Machine` and the seven machine-wide fields

**Phase:** A1 · **Depends on:** 1 · **Crates:** `fluxer-core`, then `fluxer-ui`, then `apps/fluxer`. A public field moves; the compiler demands the rename everywhere at once. Mechanical.

**Goal:** spec §5.2. `update`, `shell`, `overlay`, `games`, `streamer`, `utc_offset` and `rejoin` move from `App` to `Machine`. `App` gets `pub machine: Arc<Machine>`. Reducers write through `Arc::make_mut(&mut self.machine)` until Task 10.

**Files:**
- Create: `crates/fluxer-core/src/machine/mod.rs`:
  ```rust
  #[derive(Clone, Debug, Default)]
  pub struct Machine {
      pub update: UpdateState,
      pub shell: ShellState,
      pub overlay: OverlayState,
      pub games: GamesState,
      pub streamer: StreamerState,
      pub(crate) utc_offset: UtcOffset,
      pub(crate) rejoin: crate::rejoin::Rejoin,
  }
  ```
  with `Machine::utc_offset(&self) -> UtcOffset` and `Machine::local(&self, at: Timestamp) -> OffsetDateTime`.
- Modify:
  - `crates/fluxer-core/src/{app.rs,lib.rs}` (`pub use machine::Machine;`)
  - the core files that read the fields
  - `crates/fluxer-ui/src/**`: `app.update` → `app.machine.update`, and likewise for `shell`, `overlay`, `games` and `streamer`; `App::utc_offset` and `App::local` keep their signatures and delegate
  - `apps/fluxer/src/**`
  - test files: renames only
- Test: `crates/fluxer-core/src/machine/mod.rs` (unit)

- [ ] **Step 1: Failing test.** `app_starts_with_a_default_machine`: `App::new(..).machine` equals the defaults field by field, and two clones share the `Arc` (`Arc::ptr_eq`).
- [ ] **Step 2:** move the fields. Record the rename commands in the PR.
- [ ] **Step 3: Verify.**
  - `cargo test -p fluxer-core`, `-p fluxer-ui`, `-p fluxer`;
  - `io_baseline_is_unchanged`;
  - no golden in the diff;
  - the gate.
- [ ] **Step 4: Commit** `refactor(core): Machine holds the machine-wide fields`.

**No existing golden changes.** **Must not:** change any reducer's logic or order.

### Task 4: `fluxer-core` the two halves of the local settings, as types

**Phase:** A1 · **Depends on:** —

**Goal:** spec §10.1's split, as data only. Nothing uses it yet, so it can run beside Task 3.

**Files:**
- Create: `crates/fluxer-core/src/machine/settings.rs`:
  - `MachineSettings`: every field of `LocalSettings` except the account fields. Its `chat` becomes `ChatMachineLocal { settings: ChatSettings, hide_crosspost_nudge: bool }`.
  - `AccountLocal { instance_url: Url, participant_volumes: Box<ParticipantVolumes>, soundboard: Box<SoundboardPrefs>, stream_audio: Box<StreamAudioPrefs>, entrance: Box<EntranceListenerPrefs>, drafts: BTreeMap<Snowflake, String>, recent_searches: RecentSearches, trusted_domains: Vec<String>, forum_filters: ForumFilters, navigation: Box<NavigationStored> }`.
  - Both derive `Clone, Debug, PartialEq, Eq` (as `LocalSettings`).
  - `impl LocalSettings { pub fn split(self) -> (MachineSettings, AccountLocal); pub fn join(machine: MachineSettings, account: AccountLocal) -> LocalSettings }`
  - `impl AccountLocal { pub fn new(instance_url: Url) -> Self }`
  - the stored account list, consumed by Tasks 7 and 14: `#[derive(Clone, Debug, PartialEq, Eq)] pub struct AccountRecord { pub key: AccountKey, pub instance: Url, pub user_id: Option<Snowflake>, pub username: Option<String>, pub avatar: Option<String> }` and `#[derive(Clone, Debug, Default, PartialEq, Eq)] pub struct AccountsStored { pub accounts: Vec<AccountRecord>, pub front: Option<AccountKey>, pub next_key: u32 }`
- Create: `crates/fluxer-core/src/client/key.rs`, with a `client/mod.rs` that only declares it until Task 9: `#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)] pub struct AccountKey(u32)` with `pub const FIRST: AccountKey`, `pub fn get(self) -> u32`, `pub fn from_stored(n: u32) -> Option<AccountKey>` (0 → `None`) and `impl Display` (`a{n}`)
- Modify: `crates/fluxer-core/src/machine/mod.rs` (`pub mod settings;` — registration line only, Task 3 owns the rest), `crates/fluxer-core/src/lib.rs`, README
- Test: `crates/fluxer-core/src/machine/settings.rs` (unit)

- [ ] **Step 1: Failing tests.**
  - `join_of_split_is_identity`: over `LocalSettings::new` and over a value with every table filled (drafts, volumes, mutes, soundboard favourites, entrance mutes, stream audio entries, forum filters, navigation, rejoin, keybinds, overlay, games).
  - `split_puts_each_field_on_its_side`: a table in the test lists every `LocalSettings` field and its side. It fails when a field is added to `LocalSettings` without an entry.
  - `account_local_new_is_empty_but_for_the_instance`.
  - `account_key_display_is_a_number_with_a`.
  - `account_key_zero_is_not_stored`.
- [ ] **Step 2–4:** implement → PASS → gate. **No existing golden changes.**
- [ ] **Step 5: Commit** `feat(core): machine and account halves of the local settings`.

### Task 5: The settings split in use

**Phase:** A1 · **Depends on:** 3, 4 · **Crates:** `fluxer-core`, then `fluxer-ui`, then `apps/fluxer` (the persistence worker composes the file). Mechanical where it renames.

**Goal:**
- `App.settings: Option<LocalSettings>` becomes `App.local: Option<AccountLocal>` plus `Machine.settings: Option<MachineSettings>`.
- `PersistOp::SaveSettings(LocalSettings)` is replaced by `PersistOp::SaveMachineSettings(Box<MachineSettings>)` and `PersistOp::SaveAccountLocal(Box<AccountLocal>)`.
- The runtime keeps the last of each half (seeded from the load) and writes `LocalSettings::join(..)` with the unchanged `fluxer_platform::settings::save`.
- `PersistResult::Loaded` keeps carrying a `LocalSettings`, which `App` splits on receipt.
- On disk nothing changes.

**Files:**
- Modify:
  - `crates/fluxer-core/src/{app.rs,persist.rs,rejoin.rs,switcher.rs,shell/window.rs,chat/state.rs,chat/settings.rs,voice/mod.rs}` and every reader of `app.settings`
  - `crates/fluxer-core/src/machine/mod.rs` (field `pub settings: Option<MachineSettings>`)
  - `crates/fluxer-ui/src/**` (`app.settings.…` → `app.machine.settings.…` or `app.local.…` by field)
  - `apps/fluxer/src/runtime.rs` (`Persistence::execute` arms; `persist_op_name`)
  - tests: renames only
- Test: `crates/fluxer-core/tests/settings_halves.rs`

- [ ] **Step 1: Failing tests.**
  - `draft_change_saves_only_the_account_half`.
  - `sidebar_drag_saves_only_the_machine_half`.
  - `loaded_settings_split_into_app_and_machine`.
  - `user_volume_lives_in_the_account_half`.
  - `persist_op_debug_shows_no_draft_text`: the `Debug` of `SaveAccountLocal` prints the table names and counts only, because drafts are user text. This matches how `SaveSettings` is logged today; read `persist_op_name` first and keep its rule.
- [ ] **Step 2:** move the fields. Record the rename commands.
- [ ] **Step 3: Verify.** `io_baseline_is_unchanged` with its fixture untouched is the proof that the composed file is byte-identical. Then core, ui and app tests, and the gate.
- [ ] **Step 4: Commit** `refactor(core): account and machine halves of the settings in use`.

**No existing golden changes.**

### Task 6: Voice, window and clock: the mixed fields

**Phase:** A1 · **Depends on:** 5 · **Crates:** `fluxer-core`, then `fluxer-ui`, then `apps/fluxer`. Mechanical.

**Goal:** spec §5.2's mixed fields.
- `Voice.{local, settings, devices, transmit, mic_test, input_level, denoise_status}` move to `Machine.voice: MachineVoice`.
- `UiState.{sidebar_width, window_focused, system_reduced_motion}` move to `Machine.ui: MachineUi`.
- `Machine.clock: Clock` is added (Decision 8).
- `Machine.front: Option<AccountKey>` and `Machine.accounts: Vec<AccountBrief>` are added, empty until Task 9.
- `PresenceState` stays per account.

**Files:**
- Create:
  - `crates/fluxer-core/src/machine/voice.rs`: `#[derive(Clone, Debug, Default)] pub struct MachineVoice { pub local: LocalVoiceState, pub settings: VoiceSettings, pub devices: AudioDevices, pub transmit: Transmit, pub mic_test: bool, pub input_level: Option<InputLevel>, pub denoise_status: Option<DenoiseStatus>, pub owner: Option<AccountKey> }`. `owner` stays `None` until Task 25.
- Modify:
  - `crates/fluxer-core/src/machine/mod.rs`: `pub ui: MachineUi` (`{ sidebar_width: u16, window_focused: bool, system_reduced_motion: Option<bool> }`), `pub voice: MachineVoice`, `pub clock: Clock`, `pub front: Option<AccountKey>`, `pub accounts: Vec<AccountBrief>`. `#[derive(Clone, Debug, PartialEq, Eq)] pub struct AccountBrief { pub key: AccountKey, pub label: String, pub tooltip: Option<String>, pub health: AccountHealth }`, with `AccountHealth` declared here as `pub enum AccountHealth { Connecting, Online, Unreachable, Rejected }`.
  - `crates/fluxer-core/src/voice/**`, `ui.rs`, `notif_settings.rs` (`NotifSettings::now` unchanged; `App` copies `machine.clock` into it whenever the machine is replaced)
  - `crates/fluxer-ui/src/**`, including the 39 `app.voice.settings` reads
  - `apps/fluxer/src/{runtime.rs,voice_rt.rs,audio_rt.rs}`
  - tests: renames only
- Test: `crates/fluxer-core/src/machine/voice.rs` (unit)

- [ ] **Step 1: Failing tests.**
  - `voice_settings_change_is_seen_by_the_connection` (the e2ee reconnect path still fires).
  - `account_logout_keeps_machine_voice` (devices and settings survive `Logout`, as `reduce_settings` "logged in or not" today).
- [ ] **Step 2–3:** move → verify (as Task 5).
- [ ] **Step 4: Commit** `refactor(core): voice, window and clock fields belong to the machine`.

**No existing golden changes.**

### Task 7: `fluxer-platform` the per-account file layout

**Phase:** A2 (built early; unused until Task 15) · **Depends on:** 4

**Goal:** spec §10.1 as functions. Today's `settings.rs`, `cache.rs` and `Secrets` are not changed in behaviour.

**Files:**
- Create: `crates/fluxer-platform/src/accounts.rs`:
  - `pub fn account_config_dir(paths: &Paths, key: AccountKey) -> PathBuf` (`config_dir/accounts/<n>`)
  - `pub fn account_cache_dir(paths: &Paths, key: AccountKey) -> PathBuf`
  - `pub struct StoredClient { pub machine: MachineSettings, pub accounts: AccountsStored, pub locals: BTreeMap<AccountKey, AccountLocal> }`
  - `pub fn load_client(paths: &Paths) -> Option<StoredClient>` (`None` when `settings.toml` has no `[[accounts]]` and no `next_account_key`: an old-layout or new install)
  - `pub fn save_machine(paths: &Paths, machine: &MachineSettings, accounts: &AccountsStored) -> Result<(), SettingsError>`
  - `pub fn save_account_local(paths: &Paths, key: AccountKey, local: &AccountLocal) -> Result<(), SettingsError>`
  - `pub fn remove_account_files(paths: &Paths, key: AccountKey) -> io::Result<()>`
- Modify:
  - `crates/fluxer-platform/src/cache.rs`: `Cache::open_account(paths: &Paths, key: AccountKey) -> Cache` and `Cache::account_file(paths: &Paths, key: AccountKey) -> PathBuf`
  - `crates/fluxer-platform/src/secrets.rs`: `pub fn account_entry_user(instance: &Url, user_id: Snowflake) -> String` (`<host[:port]>#<user id>`; the port only when not the scheme's default)
  - `crates/fluxer-platform/src/settings.rs`: the `SettingsFile` shape gains `next_account_key`, `front` and `[[accounts]]`, mapping Task 4's `AccountsStored`.
  - `lib.rs`, README
- Test: `crates/fluxer-platform/tests/account_layout.rs`

- [ ] **Step 1: Failing tests.**
  - `account_toml_holds_exactly_the_account_tables`: the tables of `AccountLocal`, with today's table names (`[navigation]`, `[voice.volumes]`, `voice.local_mutes`, `[voice.soundboard]`, `[voice.entrance]`, `[voice.stream_audio]`, `[chat] trusted_domains, forum_filters`, `[chat.drafts]`, `recent_searches`).
  - `machine_settings_toml_has_no_account_table`.
  - `accounts_round_trip_in_order_with_front_and_next_key`.
  - `account_files_are_user_only_on_unix` (mode 600, as `settings.toml`).
  - `remove_deletes_only_that_account` (config and cache).
  - `entry_user_includes_a_non_default_port`: `localhost:4567#1554…`, and `fluxer.forked.io#1554…` without a port.
  - `unknown_keys_in_account_toml_are_kept_set_aside_as_settings_toml_does`.
  - `corrupt_account_toml_is_set_aside_and_defaults_load`.
- [ ] **Step 2–4:** implement → PASS → gate. **No existing golden changes.**
- [ ] **Step 5: Commit** `feat(platform): per-account settings and cache layout`.

### Task 8: `fluxer-platform` the upgrade and the keyring naming

**Phase:** A2 · **Depends on:** 7

**Goal:** spec §10.4, idempotent at every step (Review Focus 3).

**Files:**
- Create: `crates/fluxer-platform/src/upgrade.rs`:
  - `pub fn upgrade_if_needed(paths: &Paths) -> UpgradeOutcome`
  - `pub enum UpgradeOutcome { NothingToDo, FreshInstall, Upgraded { key: AccountKey, user_id: Option<Snowflake> }, Failed(String) }`
  - `pub fn rekey_token(tokens: &dyn TokenStore, instance: &Url, user_id: Snowflake) -> Result<bool, SecretsError>`. It copies the host entry to `account_entry_user`, reads it back, and deletes the host entry only when the read-back matches. It returns whether it moved anything.

  The upgrade's steps, in order:
  1. copy `settings.toml` to `settings.toml.pre-accounts` (kept if present);
  2. write `accounts/1/account.toml` from the old file's account tables;
  3. move `cache.sqlite3` to `accounts/1/cache.sqlite3` (rename; copy-then-delete across filesystems);
  4. read the user id from the moved cache's `READY`;
  5. rewrite `settings.toml` without the account tables, with `[[accounts]]` (key 1, `instance_url`, the user id, username and avatar from the cached `READY` if any) and `front = 1`, `next_account_key = 2`. This rewrite is the commit point: before it, a restart redoes every step from the copies; after it, `load_client` sees the new layout.
- Modify: `lib.rs`, README
- Test: `crates/fluxer-platform/tests/upgrade.rs` with fixture `fixtures/upgrade/one_account/` (a one-account `settings.toml` with drafts, navigation, volumes, rejoin; a `cache.sqlite3` built by the test from `fixtures/gateway/ready.json`)

- [ ] **Step 1: Failing tests.**
  - `upgrade_moves_each_table_to_its_file`.
  - `upgrade_keeps_a_backup_named_pre_accounts`.
  - `upgrade_moves_the_cache`.
  - `upgrade_reads_the_user_id_from_the_cache`.
  - `upgrade_without_cache_leaves_user_id_unknown`.
  - `upgrade_twice_is_nothing_to_do`.
  - `upgrade_resumes_after_a_stop_at_every_step`: for k in 1..=5, run steps 1..k, then `upgrade_if_needed`; the result equals the uninterrupted one, file for file.
  - `fresh_install_writes_no_account`.
  - `rekey_moves_the_token_after_read_back` (`MemoryTokenStore`: calls `Load(host)`, `Save(host#id)`, `Load(host#id)`, `Clear(host)`).
  - `rekey_keeps_the_old_entry_when_read_back_differs`.
  - `rekey_with_no_old_entry_does_nothing`.
  - `upgrade_logs_no_username_or_token` (log capture).
- [ ] **Step 2–4:** implement → PASS → gate. **No existing golden changes.**
- [ ] **Step 5: Commit** `feat(platform): the one-way upgrade to per-account storage`.

**Must not:** touch the OS keyring in a test; delete `settings.toml.pre-accounts` ever.

### Task 9: `fluxer-core` `Client` with exactly one account

**Phase:** A1 · **Depends on:** 6

**Goal:**
- `Client`, `Account`, `ClientEvent`, `ClientAction`, `ClientView` and `ClientSnapshot` exist.
- `Client::apply` forwards every event to its one account's `App::apply` and copies the account's machine back.
- Ids are counted by `Client`.

**Files:**
- Create:
  - `crates/fluxer-core/src/client/mod.rs`:
    ```rust
    #[derive(Clone)]  // Debug by hand: keys and counts only
    pub struct Account { pub key: AccountKey, pub app: Arc<App> }
    pub struct Client {
        machine: Arc<Machine>,
        accounts: Vec<Account>,          // rail order
        front: Option<AccountKey>,
        adding: Option<Account>,         // Decision 5
        next_key: u32,
        next_id: u64,
    }
    impl Client {
        pub fn new(config: CoreConfig) -> Client;              // one account, key FIRST, in front
        pub fn apply(&mut self, event: ClientEvent) -> Vec<(Option<AccountKey>, Effect)>;
        pub fn machine(&self) -> &Arc<Machine>;
        pub fn accounts(&self) -> &[Account];
        pub fn front(&self) -> Option<AccountKey>;
        pub fn account(&self, key: AccountKey) -> Option<&Account>;
        pub fn shown(&self) -> &Account;                       // adding if any, else front
        pub fn view(&self) -> ClientView<'_>;
        pub fn snapshot(&self) -> ClientSnapshot;
        pub fn set_clock(&mut self, clock: Clock);
    }
    ```
  - `crates/fluxer-core/src/client/event.rs`:
    ```rust
    pub enum ClientEvent {
        Account(AccountKey, CoreEvent),
        Front(CoreEvent),       // the shown account, or the machine (sorted by scope, Task 10)
        Machine(CoreEvent),
        Client(ClientAction),
    }
    pub enum ClientAction {
        BringToFront(AccountKey),
        StartAdding { instance: Option<Url> },
        CancelAdding,
        Remove(AccountKey),
        Move { key: AccountKey, up: bool },
    }
    ```
  - `crates/fluxer-core/src/client/view.rs`:
    ```rust
    pub struct ClientView<'a> {
        pub machine: &'a Machine,
        pub accounts: Vec<(AccountKey, &'a App)>,
        pub front: Option<AccountKey>,
    }
    impl<'a> ClientView<'a> {
        pub fn solo(app: &'a App) -> ClientView<'a>;           // key FIRST, in front
        pub fn front_app(&self) -> Option<&'a App>;
    }
    #[derive(Clone)]  // Debug by hand
    pub struct ClientSnapshot {
        pub machine: Arc<Machine>,
        pub accounts: Vec<(AccountKey, Arc<App>)>,
        pub front: Option<AccountKey>,
        pub adding: Option<(AccountKey, Arc<App>)>,
    }
    impl ClientSnapshot {
        pub fn shown(&self) -> (AccountKey, &Arc<App>);
        pub fn front_app(&self) -> Option<&Arc<App>>;
        pub fn view(&self) -> ClientView<'_>;
        pub fn from_parts(machine: Arc<Machine>, accounts: Vec<(AccountKey, Arc<App>)>,
                          front: Option<AccountKey>, adding: Option<(AccountKey, Arc<App>)>) -> ClientSnapshot;
    }
    ```
- Modify: `crates/fluxer-core/src/app.rs` (`pub(crate) fn apply_with_ids(&mut self, event: CoreEvent, next_id: &mut u64) -> Vec<Effect>`; `App::apply` calls it with its own counter), `crates/fluxer-core/src/ids.rs` (doc: ids are unique per `Client`), `lib.rs` (`pub use client::{Client, Account, AccountKey, ClientEvent, ClientAction, ClientView, ClientSnapshot};`), README
- Test: `crates/fluxer-core/tests/client_one_account.rs`

- [ ] **Step 1: Failing tests.**
  - `new_client_has_one_account_in_front`.
  - `front_event_reaches_the_account`.
  - `effects_carry_the_account_key`.
  - `effect_ids_continue_across_events_from_one_counter`: the ids of 3 API effects from 3 events are 1, 2, 3, as `App` counts today.
  - `timer_ids_and_effect_ids_share_the_counter`.
  - `snapshot_shares_the_apps`: `Arc::ptr_eq` before any change.
  - `client_debug_shows_no_token`: after a login, `format!("{client:?}")` and `format!("{snapshot:?}")` contain neither the fixture token nor the username.
  - `view_solo_has_one_account_in_front`.
- [ ] **Step 2–4:** implement → PASS → gate. **No existing golden changes.**
- [ ] **Step 5: Commit** `feat(core): Client with one account`.

### Task 10: `fluxer-core` machine reducers out of `App`; machine requests; `machine_changed`

**Phase:** A1 · **Depends on:** 9

**Goal:** spec §5.2 "Writing machine state".
- After this task `App::apply_account` never writes `Machine`.
- Machine events run `machine::reduce` once.
- Account reducers that changed machine state return `MachineRequest`s.
- `Client` applies them and calls `App::machine_changed` on the accounts.
- `App::apply` keeps today's behaviour as the solo composition (Decision 2).

**Files:**
- Create:
  - `crates/fluxer-core/src/machine/scope.rs`: `#[derive(Clone, Copy, Debug, PartialEq, Eq)] pub enum Scope { Machine, Account }`; `pub fn scope(event: &CoreEvent) -> Scope`. Machine scope covers:
    - `Audio`, `Capture`, `Camera`, `Update`, `Idle`, `Shell`, `Overlay`, `Games`, `Streamer` and `SystemUtcOffset`;
    - the `UserAction`s of Appearance, Voice & Video, Keybinds, Notifications-sound and Update settings;
    - `SidebarResized`, `WindowFocus`, `WindowVisible`, `ToggleSelfMute`, `ToggleSelfDeaf`, `SetVoiceSetting`, `SetInputDevice`, `SetOutputDevice`, `SetStreamOutputDevice`, `PttKey`, `StartMicTest`, `StopMicTest`, `RefreshAudioSources`, `SetNotificationsEnabled`, `SetStatusApiEnabled`, `RegenerateStatusToken`, `SystemReducedMotion` and `Settings(SettingsAction::Local(_))`.

    Everything else is account scope. The list is the test's table and the function's match; a new `UserAction` without an arm fails to compile (no `_` arm on `UserAction`).
  - `crates/fluxer-core/src/machine/request.rs`:
    ```rust
    pub enum MachineRequest {
        CallJoined,                                  // this account's voice connection is in a call
        CallLeft,
        Rejoin(crate::rejoin::RejoinRequest),        // Remember(VoiceRejoin) | Forget(&'static str)
        SessionChanged { logged_in: bool },          // shell::instance's pending links
        BringToFront(AccountKey),                    // a quick switcher "Switch to" row (Task 17)
    }
    ```
    The task's first step inventories every `Arc::make_mut(&mut self.machine)` that Tasks 3–6 left inside account reducers. Each becomes one of these variants or a variant appended with a doc line; the PR lists the inventory.
  - `crates/fluxer-core/src/machine/reduce.rs`:
    - `pub struct MachineOutput { pub effects: Vec<Effect>, pub follow_ups: Vec<CoreEvent> }`
    - `pub fn reduce(machine: &mut Machine, event: &CoreEvent, view: &ClientView<'_>, next_id: &mut u64) -> MachineOutput`
    - `pub fn apply_request(machine: &mut Machine, from: AccountKey, request: MachineRequest, view: &ClientView<'_>, next_id: &mut u64) -> MachineOutput`
- Modify `crates/fluxer-core/src/app.rs`:
  - `pub struct AccountOutput { pub effects: Vec<Effect>, pub requests: Vec<MachineRequest>, pub follow_ups: Vec<CoreEvent> }`
  - `impl App { pub fn apply_account(&mut self, event: CoreEvent, next_id: &mut u64) -> AccountOutput; pub fn machine_changed(&mut self, old: &Machine, new: Arc<Machine>, next_id: &mut u64) -> Vec<Effect>; }`
  - `App::apply` = `apply_account`, then for each request `apply_request` on `Arc::make_mut(&mut self.machine)`, then `machine::reduce` for machine-scope events, then `machine_changed`, then the aggregators over `ClientView::solo`, then the follow-ups, in today's order (Decision 3). Where today a machine reducer runs between two account reducers, `apply_account` takes a `MachineStep` closure parameter in a private variant. The PR names each such point.

  `machine_changed` reacts to:
  - mute or deafen change → the owner's op 4 (today the connection's `reduce_connection` on `ToggleSelfMute`);
  - idle or games change → `presence.sync_activity` / `reduce_own` (spec §9);
  - `voice.settings.experimental_e2ee` → `sync_e2ee_capability`;
  - `clock` → `notif_settings.set_clock`;
  - `front` change → players closed when leaving (Decision 7);
  - `ui.window_focused` → `read_state.follow_view`.
- Modify `crates/fluxer-core/src/client/mod.rs`: `Client::apply` sorts by `scope`, routes, applies requests, replaces every account's `Arc<Machine>` after a change (`machine_changed` on each), and returns the effects tagged `None` for machine effects and `Some(key)` for an account's.
- Modify `crates/fluxer-core/src/rejoin.rs` (`RejoinRequest`), `shell/instance.rs` (takes `logged_in` from the request), `overlay/` (joined call from the requests), README.
- Test: `crates/fluxer-core/tests/client_machine.rs`

- [ ] **Step 1: Failing tests.**
  - `client_with_one_account_matches_solo_apply`: every `CoreEvent` sequence the core acceptance tests build (collected through a `#[cfg(test)]` recorder in `tests/common` that wraps `App::apply`) is replayed through `App::apply` on one copy and `Client::apply` on another. The effects (keys dropped) are equal in value and order, and the final `App`s are equal on every `PartialEq` domain.
  - `apply_account_never_writes_machine`: `Arc::ptr_eq(before, after)` for every account-scope event of the replay.
  - `machine_actions_never_reach_apply_account`: a counting `App` wrapper in the test sees no machine-scope event.
  - `scope_table_matches_scope_fn`.
  - `mute_change_makes_the_call_owner_send_op4`.
  - `idle_change_updates_every_accounts_presence` (one account here; Task 26 adds several).
  - `e2ee_change_reconnects_the_logged_in_account`.
  - `leaving_the_front_closes_that_accounts_players`.
- [ ] **Step 2–4:** implement → PASS → `io_baseline_is_unchanged` → gate. **No existing golden changes.**
- [ ] **Step 5: Commit** `refactor(core): only Client writes the machine`.

### Task 11: `fluxer-core` the aggregators read a `ClientView`

**Phase:** A1 · **Depends on:** 9 (parallel with Task 10: it owns `shell/{badge,tray,notif_prefs}.rs` and `notifications.rs`; Task 10 changes only the call lines in `app.rs` and `client/mod.rs`, which are registration lines for this pair)

**Goal:** spec §5.2. `badge`, `tray::sync`, `notification_for` and `notif_prefs::follow` take the view, not `&App`.

**Files:**
- Modify:
  - `crates/fluxer-core/src/shell/badge.rs`: `pub fn badge(view: &ClientView<'_>) -> BadgeState`; `pub(crate) fn follow(view: &ClientView<'_>, shell: &mut ShellState, event: &CoreEvent, from: Option<AccountKey>, notified: bool, effects: &mut Vec<Effect>)`.
  - `crates/fluxer-core/src/shell/tray.rs`: `pub fn tray_model(view: &ClientView<'_>) -> Option<TrayModel>`; `pub(crate) fn sync(view: &ClientView<'_>, shell: &mut ShellState, effects: &mut Vec<Effect>)`.
  - `crates/fluxer-core/src/notifications.rs`: `pub(crate) fn notification_for(view: &ClientView<'_>, from: AccountKey, event: &CoreEvent) -> Option<Notification>`. `on_click` stays per account.
  - `crates/fluxer-core/src/shell/notif_prefs.rs`: `pub(crate) fn follow(view: &ClientView<'_>, event: &CoreEvent, effects: &mut Vec<Effect>)`; `sound_volume`, `mention_preference` and `notifications_page` take `&Machine` where they read only the machine, else stay on `&App`.
  - callers in `crates/fluxer-ui/src/**` that call `badge`/`tray_model` with `&App`: `ClientView::solo(app)` (two lines; the only `fluxer-ui` change, a registration-size edit)
  - README
- Test: unit tests in each file

- [ ] **Step 1: Failing tests.**
  - `badge_of_solo_view_equals_old_badge_of_app`: every badge fixture of the existing badge tests through `ClientView::solo`.
  - `tray_model_of_solo_view_unchanged`.
  - `notification_of_solo_view_unchanged`.
  - `badge_sums_mentions_over_two_accounts` (a hand-built two-account view).
  - `tray_unread_is_any_account_unread`.
  - `notification_reads_only_the_from_account`: a view where another account has a channel of the same id named differently; the text uses the `from` account's name.
- [ ] **Step 2–4:** implement → PASS → gate. **No existing golden changes.**
- [ ] **Step 5: Commit** `refactor(core): badge, tray and notifications read the client view`.

### Task 12: `apps/fluxer` the runtime drives `Client`

**Phase:** A1 · **Depends on:** 10, 11

**Goal:**
- `Executor` holds `client: Client` instead of `app: Arc<App>`, executes `(Option<AccountKey>, Effect)`, and publishes `Arc<ClientSnapshot>` beside today's `AppSnapshot`.
- `Runtime::start()` keeps its signature. Its `Sender<CoreEvent>` feeds `ClientEvent::Front`.
- Still one API client, gateway and epoch.

**Files:**
- Modify:
  - `apps/fluxer/src/runtime.rs`:
    - `Handle::client_snapshots(&self) -> watch::Receiver<Arc<ClientSnapshot>>`
    - `Handle::client_events(&self) -> mpsc::Sender<ClientEvent>`
    - `Handle::snapshots()` keeps `watch::Receiver<AppSnapshot>`, publishing `ClientSnapshot::shown().1`
    - `IoEvent::Core` becomes `IoEvent::Client(ClientEvent)`
    - timers fire as `ClientEvent::Account(key, CoreEvent::Timer(id))` or `ClientEvent::Machine(..)` by the key the `Schedule` effect carried
    - `dispatch` takes `ClientEvent`
  - `apps/fluxer/src/{shell_rt.rs,shortcuts_rt.rs,overlay_rt.rs,keep_awake_rt.rs,debug_info.rs}`: `follow(&App)` → `follow(&ClientSnapshot)` or `(&Machine, Option<&App>)`, whichever each reads, listed in the PR
  - `apps/fluxer/src/lib.rs` (`pub use fluxer_core::{ClientEvent, ClientSnapshot};`)
  - README
- Test: `apps/fluxer/tests/client_runtime.rs`

- [ ] **Step 1: Failing tests.**
  - `front_sender_still_drives_the_account`: the existing `runtime.rs` login test, run through `client_events()` with `ClientEvent::Front`.
  - `client_snapshot_and_app_snapshot_agree`.
  - `timer_returns_to_its_account`.
  - `machine_timer_returns_to_the_machine`.
- [ ] **Step 2–4:** implement → PASS → every `apps/fluxer/tests/*` unchanged → `io_baseline_is_unchanged` → gate. **No existing golden changes.**
- [ ] **Step 5: Commit** `refactor(app): the runtime drives Client`.

### Task 13: `apps/fluxer` machine runtime and account links

**Phase:** A1 (last) · **Depends on:** 12

**Goal:** spec §5.3. `Executor` splits into `MachineRuntime` and one `AccountLink` per account, with exactly one link in this phase.

**Files:**
- Create:
  - `apps/fluxer/src/machine_rt.rs`: `pub(crate) struct MachineRuntime { voice, capture, paired, camera, desktop, media, previews, update, exit_for_update, shell, shortcuts, overlay, games, streamer, status, status_settings, status_control, files, notify_tx }`, moved from `Executor` unchanged. It has `pub(crate) fn execute(&mut self, from: Option<AccountKey>, effect: Effect, links: &mut AccountLinks)` (voice and media need the owner's link for tokens and hosts) and `pub(crate) fn follow(&mut self, snapshot: &ClientSnapshot)`.
  - `apps/fluxer/src/account_link.rs`: `pub(crate) struct AccountLink { key: AccountKey, api: Option<ApiClient>, epoch: u64, gateway: Option<GatewayLink>, generation: u64, sudo: SudoTokens, account: AccountRuntime, swap: TokenSwap, uploads: Uploads, media_hosts: Vec<Url>, persistence: Persistence }`. It has `pub(crate) fn execute(&mut self, effect: Effect, token_before: Option<&SecretString>)`, `pub(crate) fn on_api(&mut self, epoch: u64, event: CoreEvent) -> Option<CoreEvent>`, `pub(crate) fn on_gateway(&mut self, generation: u64, event: CoreEvent) -> Option<CoreEvent>` and `pub(crate) fn stop(self)`. `pub(crate) type AccountLinks = BTreeMap<AccountKey, AccountLink>`.
- Modify:
  - `apps/fluxer/src/runtime.rs`: `Executor { client, machine: MachineRuntime, links: AccountLinks, … }`; `IoEvent::{Api, Gateway, NewToken}` gain `key: AccountKey`; the epoch check is per link.
  - `apps/fluxer/src/{upload_rt.rs,admin_rt.rs,account_rt.rs,media_rt.rs}`: signatures take the link's parts.
  - `apps/fluxer/src/voice_rt.rs`: tokens and op 4 through `links[owner]`. With one account the owner is that account.
  - README
- Test: `apps/fluxer/tests/account_link.rs`

- [ ] **Step 1: Failing tests.**
  - `answer_of_an_earlier_epoch_of_the_same_link_is_dropped`.
  - `api_effect_runs_on_its_accounts_link`.
  - `machine_effect_runs_once`.
  - `logout_stops_only_the_links_uploads_and_sudo`.
- [ ] **Step 2–4:** implement → PASS → every existing test → `io_baseline_is_unchanged` → gate. **No existing golden changes.**
- [ ] **Step 5: Commit** `refactor(app): a machine runtime and one link per account`.

**End of A1.** The orchestrator dispatches a Preview build and records the green gate on Linux and Windows in the milestone. This is the point where spec §16 Q1 (merge A1 early) can be decided by Charles.

---

## Phase A2 — storage, still one account

### Task 14: `fluxer-core` account records and the per-account load

**Phase:** A2 · **Depends on:** 7, 13

**Goal:**
- `Client` is built from what storage holds: the records, the front, the next key, each account's local half, token and cached `READY`.
- It emits the record writes.
- When an account's user id becomes known, it asks for the keyring re-key.

**Files:**
- Consumes: `AccountRecord` and `AccountsStored` (Task 4, `machine/settings.rs`); the `StoredClient` shape (Task 7).
- Modify `crates/fluxer-core/src/client/event.rs` (append):
  ```rust
  ClientEvent::Loaded(Box<ClientLoad>)
  pub struct ClientLoad { pub machine: MachineSettings, pub stored: AccountsStored, pub accounts: Vec<LoadedAccount> }
  pub struct LoadedAccount { pub key: AccountKey, pub token: Option<SecretString>,
                             pub local: AccountLocal, pub cached_ready: Option<Box<ReadyPayload>> }  // Debug by hand
  ```
- Modify `crates/fluxer-core/src/persist.rs` (append):
  - `PersistOp::SaveAccounts(AccountsStored)` (a machine effect, key `None`)
  - `PersistOp::RekeyToken { user_id: Snowflake }` (an account effect)
- Modify `crates/fluxer-core/src/client/mod.rs`:
  - `Client::from_load(config: CoreConfig, load: ClientLoad) -> (Client, Vec<(Option<AccountKey>, Effect)>)`. Each account's `App` receives `CoreEvent::Persisted(PersistResult::Loaded { token, settings: LocalSettings::join(machine.clone(), local), cached_ready })`, so `App`'s load path is unchanged.
  - The first live `READY` or `Me` of an account whose record lacks `user_id` (or whose username or avatar changed) updates the record, emits `SaveAccounts`, and, the first time only, `(Some(key), RekeyToken { user_id })`.
  - With no account stored, the client starts with `adding = Some(..)` and no front: the login screen, as today's logged-out start.
- Modify README.
- Test: `crates/fluxer-core/tests/client_records.rs`

- [ ] **Step 1: Failing tests.**
  - `load_builds_accounts_in_record_order_with_front`.
  - `no_accounts_starts_adding_with_the_default_instance`.
  - `first_ready_fills_the_record_and_asks_for_rekey_once`.
  - `username_change_saves_the_record_without_rekey`.
  - `account_events_after_load_are_as_today`: `client_with_one_account_matches_solo_apply`, rerun from a `ClientLoad`.
- [ ] **Step 2–4:** implement → PASS → gate. **No existing golden changes.**
- [ ] **Step 5: Commit** `feat(core): account records and the per-account load`.

### Task 15: `apps/fluxer` storage, upgrade and keyring wired in

**Phase:** A2 (last) · **Depends on:** 8, 14

**Goal:** spec §10.1, §10.4 live.
- The runtime runs `upgrade_if_needed` before the first load and loads with `load_client`.
- It writes the machine half with `save_machine`, each account half with `save_account_local`, and each cache with `Cache::open_account`.
- It stores tokens under `account_entry_user`, using the host entry until the user id is known. It carries out `RekeyToken` with `rekey_token`.
- Its logs name accounts by key.

**Files:**
- Modify: `apps/fluxer/src/{runtime.rs,account_link.rs}` (`Persistence` per link; machine persistence in `MachineRuntime`), `apps/fluxer/src/main.rs` (the upgrade before `Runtime::start`; its outcome logged), `apps/fluxer/src/logging.rs` (the `account` field), README
- Modify fixtures: `fixtures/io_baseline/*`, regenerated **on purpose**. The PR shows the diff, which must be exactly the §10.1 layout: `settings.toml` without account tables plus `[[accounts]]`; `accounts/1/account.toml`; `accounts/1/cache.sqlite3`; keyring calls on `127.0.0.1:<port>#<id>` after `READY`.
- Test: `apps/fluxer/tests/storage_runtime.rs`

- [ ] **Step 1: Failing tests.**
  - `fresh_start_shows_login_and_writes_no_account`.
  - `login_creates_account_1_with_its_files`.
  - `restart_signs_in_again_with_drafts_and_last_channel`.
  - `recorded_one_account_install_upgrades_signed_in` (from `fixtures/upgrade/one_account`, token in `MemoryTokenStore` under the host entry; after start the token is under `host#id`, the host entry is gone, the drafts and the last channel are back).
  - `upgrade_without_cached_ready_rekeys_after_first_ready`.
  - `logout_deletes_the_entry_the_account_dir_and_its_cache`.
  - `logs_name_accounts_by_key_only`: the captured log of the run contains no username, no user id and no token, and contains `account=a1`.
- [ ] **Step 2–4:** implement → PASS → gate. **No existing golden changes.**
- [ ] **Step 5: Commit** `feat(app): per-account storage, upgrade and keyring entries`.

**End of A2.**

---

## Phase B — several accounts

### Task 16: `fluxer-core` add, remove, reorder, front, health

**Phase:** B · **Depends on:** 15

**Goal:** spec §6.2–§6.5 and §10.2 in core, with two and three accounts.

**Files:**
- Modify `crates/fluxer-core/src/client/accounts.rs`:
  - `ClientAction::StartAdding { instance }` makes `adding` with a fresh key. The instance defaults to the front account's.
  - `adding`'s session reaching a user:
    - (origin, user id) already signed in → `adding` is discarded and that account comes to the front;
    - else it is appended, saved (`SaveAccounts`), connected and brought to the front.
  - `CancelAdding` discards it and stores nothing.
  - `Remove(key)` emits `(Some(key), Api Logout)` then `(Some(key), Persist ClearToken)`, drops the account, saves, and moves the front to the neighbour. Removing the last one starts `adding` (login screen).
  - `Move { key, up }` reorders and saves.
  - `BringToFront` sets `machine.front` and saves `front`.
  - `UserAction::Logout` from the front account is `Remove(front)` (spec §6.5).
  - A rejected token (`GatewayState::AuthFailed` or a 401) keeps the account and its data. A login on it with another user id is treated as adding (Review Focus 4). One with the same user id is accepted into it.
- Modify `crates/fluxer-core/src/client/health.rs`: `pub fn health(app: &App) -> AccountHealth`:
  - `Connecting` while restoring or reconnecting;
  - `Unreachable` after the existing network-failure state;
  - `Rejected` after `AuthFailed`;
  - `Online` otherwise.

  `Client` refreshes `machine.accounts: Vec<AccountBrief>` after every event that changes a label or a health.
- Modify `crates/fluxer-core/src/selectors/accounts.rs`: `pub fn group_label(records: &[AccountRecord], key: AccountKey) -> (String, Option<String>)`. The text is the host without `www.`. When two accounts share an origin, it is the username, with the host as the tooltip.
- Modify README.
- Test: `crates/fluxer-core/tests/client_accounts.rs`

- [ ] **Step 1: Failing tests.** All with two or three accounts built through `StartAdding` and the login fixtures of both worlds.
  - `add_second_account_appends_and_fronts`.
  - `add_same_user_twice_only_fronts`.
  - `cancel_adding_stores_nothing`.
  - `event_for_a_never_changes_b`: every gateway fixture applied to A; B's `App` is `==` before and after.
  - `colliding_ids_stay_apart`: the same guild and channel ids on A and B with different names; a `MESSAGE_CREATE` on B changes only B's unread.
  - `garbage_for_b_never_panics_and_leaves_a_unchanged`: each gateway fixture with truncated arrays, missing optional members and ids of A's guilds.
  - `remove_signs_out_only_that_account`.
  - `remove_last_shows_login`.
  - `logout_removes_only_the_front_account`.
  - `move_up_and_down_reorders_and_saves`.
  - `rejected_token_keeps_the_account_and_its_data`.
  - `relogin_as_same_user_is_accepted_into_the_account`.
  - `relogin_as_another_user_adds_instead_of_replacing`.
  - `labels_are_hosts_without_www`.
  - `labels_are_usernames_when_two_share_an_origin`.
  - `same_host_other_port_is_two_labels_by_host_and_port`.
  - `health_follows_gateway_states`.
  - `five_accounts_have_unique_keys_and_ids` (spec §10.3).
  - `keys_are_never_reused_after_remove`.
- [ ] **Step 2–4:** implement → PASS → gate. **No existing golden changes.**
- [ ] **Step 5: Commit** `feat(core): add, remove and order accounts`.

### Task 17: `fluxer-core` selectors for the rail, the Accounts tab and the quick switcher

**Phase:** B · **Depends on:** 16

**Goal:** what the new views read, as data.

**Files:**
- Modify `crates/fluxer-core/src/selectors/accounts.rs`:
  - `#[derive(Clone, Debug, PartialEq, Eq)] pub struct AccountRow { pub key: AccountKey, pub username: String, pub avatar: Option<String>, pub host: String, pub health: AccountHealth, pub front: bool, pub can_move_up: bool, pub can_move_down: bool }`
  - `pub fn accounts_tab(view: &ClientView<'_>, records: &[AccountRecord]) -> Vec<AccountRow>`
  - `pub fn settings_header(machine: &Machine) -> Option<String>` (`None` with one account)
  - `pub fn home_mentions(app: &App) -> u32`
- Modify `crates/fluxer-core/src/switcher.rs`: "Switch to {label}" rows from `machine.accounts` other than the front, only with several accounts. Choosing one returns `MachineRequest::BringToFront`.
- Modify `crates/fluxer-core/src/event.rs`: `SettingsTab::Accounts`, appended.
- Modify `crates/fluxer-core/src/settings_tabs.rs`: its owner and group (Your account, after My Account).
- Modify README.
- Test: `crates/fluxer-core/tests/account_selectors.rs`

- [ ] **Step 1: Failing tests.**
  - `accounts_tab_rows_in_rail_order_with_state`.
  - `first_row_cannot_move_up_last_cannot_move_down`.
  - `one_account_tab_has_one_row`.
  - `switcher_lists_other_accounts_only_with_several`.
  - `switch_to_row_brings_that_account_forward`.
  - `switcher_with_one_account_unchanged`: the existing switcher tests' rows, equal.
  - `settings_header_names_the_account_only_with_several`.
  - `home_mentions_sums_dm_mentions`.
- [ ] **Step 2–4:** implement → PASS → gate. **No existing golden changes.** `SettingsTab::Accounts` is not yet in the nav: `nav.rs` is Task 22's.
- [ ] **Step 5: Commit** `feat(core): selectors for accounts`.

### Task 18: `apps/fluxer` several account links

**Phase:** B · **Depends on:** 2, 16

**Goal:** spec §5.3.
- One `AccountLink` per account, the adding account included.
- At start, all accounts connect in parallel; none waits for another.
- `Remove` stops and drops the link and deletes its files.
- Each link's `ApiClient`, gateway and uploads send its token only to origins of its own endpoints, through `AllowedOrigins`.

**Files:**
- Create: `apps/fluxer/src/origins.rs`: `#[derive(Clone, Debug, Default)] pub(crate) struct AllowedOrigins(Vec<url::Origin>)` with `pub(crate) fn of_endpoints(well_known: &WellKnown) -> AllowedOrigins`, `pub(crate) fn allows(&self, url: &Url) -> bool` and `pub(crate) fn union(sets: impl IntoIterator<Item = AllowedOrigins>) -> AllowedOrigins`.
- Modify:
  - `apps/fluxer/src/{runtime.rs,account_link.rs}`: links created on the first effect of an unknown key, from `client.account(key)` or `adding`. The devserver mode spawns `DevWorlds` when the scenario names a second world.
  - `apps/fluxer/src/upload_rt.rs`: an upload URL outside the link's origins is sent without `Authorization`; if the server's protocol needs it there, the upload fails with the existing error.
  - `apps/fluxer/src/main.rs`: `--devserver multi`.
  - README
- Test: `apps/fluxer/tests/multi_account_runtime.rs` (devserver `multi` via `DevWorlds`, `MemoryTokenStore`)

- [ ] **Step 1: Failing tests.**
  - `two_accounts_on_two_worlds_connect_in_parallel`: both `READY` within the same 2 s window; the second world's `READY` arrives while the first world's gateway is held by `GatewayControl`.
  - `second_login_on_the_same_world_gets_its_own_link`.
  - `remove_stops_the_link_and_deletes_only_its_files`.
  - `five_accounts_connect` (`demo`, `demo2`, `other` and two more logins of `other`; spec §10.3).
  - `same_host_other_port_is_another_origin`: `AllowedOrigins` of world 1 does not allow `http://127.0.0.1:<world-2 port>/`.
  - `restart_reconnects_every_account_and_keeps_the_front`.
  - `logs_name_accounts_by_key_only` (two accounts).
- [ ] **Step 2–4:** implement → PASS → gate. **No existing golden changes.**
- [ ] **Step 5: Commit** `feat(app): one link per account`.

### Task 19: `fluxer-ui` the UI receives the client

**Phase:** B · **Depends on:** 13, 17 · **Crates:** `fluxer-ui`, then `apps/fluxer/src/main.rs` (the wiring: two lines).

**Goal:** spec §5.4.
- The shell subscribes to `watch::Receiver<Arc<ClientSnapshot>>` and sends `ClientEvent`s: `ClientEvent::Account(shown_key, CoreEvent)` for a view's event; `ClientEvent::Client(..)` for rail and Accounts-tab actions.
- `Local`'s per-account state lives in `AccountUi` and is parked per `AccountKey` while that account is not shown.
- `fluxer_ui::view(&App, &Local)` is unchanged.
- `fluxer_ui::view_client(&ClientSnapshot, &Local)` is added. With one account it draws exactly what `view` draws.

**Files:**
- Create: `crates/fluxer-ui/src/account_ui.rs`: `#[derive(Default)] pub struct AccountUi { … }`. Each field of `Local` that is keyed by a channel, guild, message or user id moves here: `messages`, `threads`, the composer's per-channel state, the scroll anchors, and the others the task lists in its PR from reading `Local`.
- Modify `crates/fluxer-ui/src/app.rs`:
  - `pub struct Local { pub account: AccountUi, … }`
  - `Shell { client: Arc<ClientSnapshot>, app: Arc<App> /* = client.shown().1 */, parked: HashMap<AccountKey, AccountUi>, shown: AccountKey, events: mpsc::Sender<ClientEvent>, … }`
  - `pub fn view_client<'a>(snapshot: &'a ClientSnapshot, local: &'a Local) -> Element<'a, UiMessage>`
  - `pub fn run(snapshots: watch::Receiver<Arc<ClientSnapshot>>, events: mpsc::Sender<ClientEvent>, handed: Handed)`, replacing the `Arc<App>` / `CoreEvent` pair
  - `TestDaemon` takes the same pair
- Modify `crates/fluxer-ui/src/screens/main/mod.rs`: `main::view` takes `rail: &RailModel`. `RailModel::solo(app)` is used from `view`. This task creates `rail_model.rs` with the types: `#[derive(Clone, Debug, PartialEq)] pub struct RailModel { pub groups: Vec<RailGroup>, pub add_button: bool }`; `#[derive(Clone, Debug, PartialEq)] pub struct RailGroup { pub key: AccountKey, pub label: Option<(String, Option<String>)>, pub front: bool, pub home: HomeItem, pub rail_dms: Vec<DmRowModel>, pub guilds: Vec<GuildRailItem>, pub health: AccountHealth, pub home_mentions: u32 }`; and `RailModel::solo(app: &App) -> RailModel` (one group from today's `MainModel` fields, `label: None`, `add_button: false`). The rest of the rail is Task 20's.
- Modify `apps/fluxer/src/main.rs`: `handle.client_snapshots()` and `handle.client_events()`.
- Modify `crates/fluxer-ui/tests/common/mod.rs`: `pub fn client_with(apps: Vec<App>, front: usize) -> ClientSnapshot` (keys 1..=n) and `pub fn second_world_app() -> App` (built from `fixtures/worlds/second`).
- Test: `crates/fluxer-ui/tests/client_view.rs`

- [ ] **Step 1: Failing tests.**
  - `view_client_with_one_account_equals_view`: the element trees render identical images for `basic_scenario()`. Headless render, the existing harness; `FLUXER_SCREENSHOT_TESTS` gated.
  - `view_event_goes_to_the_shown_account`.
  - `parked_scroll_is_per_account_with_colliding_channel_ids`: scroll A's channel C, switch to B (also has C), B's C starts at the bottom, back to A, A's C is where it was.
  - `removed_account_drops_its_parked_state`.
  - `window_title_follows_the_front_account`.
- [ ] **Step 2–4:** implement → PASS → all existing screenshot tests → gate. **No existing golden changes.**
- [ ] **Step 5: Commit** `feat(ui): the UI renders the client`.

### Task 20: `fluxer-ui` the grouped rail

**Phase:** B · **Depends on:** 19

**Goal:** spec §6.1.

**Files:**
- Modify `crates/fluxer-ui/src/screens/main/rail_model.rs`:
  - `pub fn rail_model(snapshot: &ClientSnapshot) -> RailModel`, filling Task 19's `RailModel`/`RailGroup` (labels from `selectors::accounts::group_label`, mentions from `selectors::accounts::home_mentions`)
  - `label` is `None` and `add_button` is `false` with one account.
- Modify `crates/fluxer-ui/src/screens/main/guild_rail.rs`:
  - one group = label (the rail's existing small-caption style), home, DMs, divider, guilds, create/join;
  - the group divider is the existing rail divider at full rail width;
  - ⊕ at the end from two accounts on;
  - a click in a group sends `ClientAction::BringToFront(key)`, then the action, to that account;
  - a non-front home carries `home_mentions`;
  - the offline mark for `Unreachable`, a warning mark for `Rejected` (home only).
- Test: `crates/fluxer-ui/tests/rail_groups.rs`. New scenes, each in Dark and `light_`:
  - `rail_two_accounts`
  - `rail_three_accounts`
  - `rail_same_instance_usernames`
  - `rail_rejected_token`
  - `rail_unread_mention_not_front`
  - `rail_unreachable`

  They are added to a new `MULTI_INSTANCE_SCREENS` const in `screenshot_suite.rs` and to `docs/screenshots/`.

- [ ] **Step 1: Failing tests.**
  - `one_account_rail_model_is_todays`.
  - `groups_in_rail_order_with_labels`.
  - `add_button_only_from_two_accounts`.
  - `click_in_other_group_fronts_then_acts`.
  - `non_front_home_shows_total_mentions`.
  - `rejected_group_has_only_home`.
  - the scene tests above.
- [ ] **Step 2–4:** implement → PASS → gate. **No existing golden changes** (only added files).
- [ ] **Step 5: Commit** `feat(ui): the rail grouped by account`.

### Task 21: `fluxer-ui` the add-account flow and an account that is not fine

**Phase:** B · **Depends on:** 19

**Goal:**
- spec §6.3: the existing login screen in the content area for `adding`, with Back, and the instance prefilled; the rail and the other accounts stay live.
- spec §6.4:
  - the reconnect banner names the instance host for `Unreachable`;
  - for `Rejected`, the login screen for that instance with the username prefilled and "Remove this account".

**Files:**
- Create:
  - `crates/fluxer-ui/src/screens/main/add_account.rs`: `pub fn view<'a>(adding: &'a App, local: &'a login::Local, rail: &'a RailModel) -> Element<'a, UiMessage>`, reusing `login::view`. Back sends `ClientAction::CancelAdding`.
  - `crates/fluxer-ui/src/screens/main/account_state.rs`
- Modify: `crates/fluxer-ui/src/screens/login/*` (an optional Back button, an optional "Remove this account" row, the username prefill; with none of them set the login screen is today's), `crates/fluxer-ui/src/app.rs` (routing)
- Test: `crates/fluxer-ui/tests/add_account.rs`. New scenes, Dark and `light_`:
  - `add_account_screen`
  - `account_unreachable_banner`
  - `account_rejected_login`
- [ ] **Step 1: Failing tests.**
  - `add_account_prefills_the_front_instance`.
  - `back_cancels_and_returns_to_the_front_account`.
  - `login_without_options_is_todays` (`login_view` goldens unchanged).
  - `rejected_login_prefills_username_and_offers_remove`.
  - `unreachable_banner_names_the_host`.
  - the scene tests.
- [ ] **Step 2–4:** implement → PASS → gate. **No existing golden changes.**
- [ ] **Step 5: Commit** `feat(ui): add an account; accounts that are not fine`.

### Task 22: `fluxer-ui` the Accounts tab and "Switch accounts" (the one-account golden changes)

**Phase:** B · **Depends on:** 19

**Goal:** spec §6.5 and two of the three one-account entry points (§6.3):
- Settings → **Accounts** (Your account group, after My Account): a row per account with Switch to, Move up, Move down, Sign out, and "Add an account";
- the settings sidebar header names the front account when there are several;
- the status popout's "Switch accounts", which opens the Accounts tab.

**Files:**
- Create: `crates/fluxer-ui/src/screens/settings/accounts.rs`
- Modify:
  - `crates/fluxer-ui/src/screens/settings/{mod.rs,nav.rs}` (one `Panel` variant; the nav row)
  - `crates/fluxer-ui/src/screens/main/status_popout.rs` ("Switch accounts", where the original has it, `StatusPopout` order)
  - `crates/fluxer-ui/tests/form_widgets_settings_rows.txt` and the `settings_nav` test
  - `docs/parity/settings.toml` (an `accounts-tab` entry, status `done`, kind fork addition)
  - `xtask/src/parity_check.rs` only if the new entry needs an owner
- Test: `crates/fluxer-ui/tests/settings_accounts.rs`. New scenes, Dark and `light_`:
  - `settings_accounts_one`
  - `settings_accounts_three`
  - `settings_accounts_rejected`
  - `status_popout_switch_accounts`

**The allowed golden changes — this task only** (spec §1, §3 A1). It regenerates, with `UPDATE_GOLDEN=1` restricted by name, exactly the goldens below that change, and no other:
- the user-settings scenes (the sidebar gains the Accounts row): `light_settings_profile`, `light_settings_voice`, `settings_accessibility`, `settings_account`, `settings_account_email_identity`, `settings_account_gated`, `settings_account_no_kit`, `settings_advanced_chat`, `settings_advanced_developer`, `settings_advanced_media`, `settings_appearance_dense`, `settings_authorized_apps`, `settings_camera_test`, `settings_chat`, `settings_client_info_footer`, `settings_companion_control`, `settings_companion_port_in_use`, `settings_desktop`, `settings_desktop_no_tray`, `settings_desktop_windows`, `settings_devices`, `settings_devices_selected`, `settings_encoder_controls_gpus`, `settings_entrance_sound`, `settings_game_activity_off`, `settings_game_activity_on`, `settings_game_activity_server_unsupported`, `settings_game_activity_unavailable`, `settings_keybinds`, `settings_keybinds_conflict`, `settings_keybinds_recording`, `settings_language`, `settings_nav_developer_mode`, `settings_notifications`, `settings_notifications_sounds_disabled`, `settings_overlay_experimental`, `settings_overlay_off`, `settings_overlay_on`, `settings_overlay_unavailable`, `settings_privacy`, `settings_privacy_calls_custom`, `settings_privacy_export_processing`, `settings_privacy_export_ready`, `settings_profile`, `settings_profile_dirty`, `settings_profile_flash`, `settings_profile_image_refused`, `settings_profile_narrow`, `settings_profile_no_banner`, `settings_screenshare`, `settings_security_off`, `settings_security_on`, `settings_streaming_privacy`, `settings_themes`, `settings_themes_light`, `settings_unsaved_bar`, `settings_unsaved_error`, `settings_unsaved_flash`, `settings_updates_section`, `settings_video_camera`, `settings_video_no_camera`, `settings_voice`;
- the status popout: `status_popout`, `status_popout_developer`.

Any golden outside these two lists that changes is a failure: stop and ask. The PR shows each changed golden next to its old version and states that only the nav column or the popout's rows moved.

- [ ] **Step 1: Failing tests.**
  - `accounts_tab_listed_after_my_account`.
  - `one_account_tab_shows_one_row_and_add`.
  - `rows_switch_move_and_sign_out_emit_client_actions`.
  - `sign_out_asks_as_my_accounts_log_out_does`.
  - `header_names_the_account_only_with_several`.
  - `switch_accounts_opens_the_accounts_tab`.
  - `changed_goldens_are_only_the_allowed_ones`: a test in `screenshot_suite.rs` that lists the two lists above as a const and fails if `git diff --name-only` against the merge base shows any other golden. It runs only in CI with git available, skipped otherwise.
  - the scene tests.
- [ ] **Step 2–4:** implement → regenerate the listed goldens → PASS → gate.
- [ ] **Step 5: Commit** `feat(ui): the Accounts tab and Switch accounts`.

### Task 23: The appearance account and "This account"

**Phase:** B · **Depends on:** 17, 19 · **Crates:** `fluxer-core` (the resolution), then `fluxer-ui` (readers and the Themes section). A rule and its readers; the window must never flicker between the two commits.

**Goal:** Decision 11, under spec §6.5: the window's appearance never changes when another account comes to the front.

**Files:**
- Modify `crates/fluxer-core/src/machine/mod.rs`: `pub appearance: AppearanceSource`, where `#[derive(Clone, Debug, Default, PartialEq)] pub struct AppearanceSource { pub account: Option<AccountKey>, pub values: crate::settings::appearance::Resolved }`. `Resolved` holds whatever `settings::appearance` resolves today from `user_settings` and `[appearance]`. The task lists the fields in the PR.
- Modify `crates/fluxer-core/src/client/mod.rs`: refresh it from the first account after every event that changes it.
- Modify `crates/fluxer-core/src/settings/appearance.rs`: picks from any front account route through `MachineRequest`, appended `MachineRequest::AppearanceWrite(..)`, to the appearance account's queue.
- Modify `crates/fluxer-ui/src/**`: the readers of synced appearance (`app_theme`, `scale_factor`, the message list's density, font and spacing inputs) read `app.machine.appearance.values`.
- Modify `crates/fluxer-ui/src/screens/settings/themes.rs`: the "This account" section only with several accounts.
- Modify `docs/parity/settings.toml`: `themes-use-desktop-app-theme` → `deviation`, citing this plan's Decision 11.
- Test: `crates/fluxer-core/tests/appearance_account.rs`, `crates/fluxer-ui/tests/themes_this_account.rs`. New scenes, Dark and `light_`:
  - `settings_themes_this_account_first`
  - `settings_themes_this_account_other`
- [ ] **Step 1: Failing tests.**
  - `window_theme_is_the_first_accounts`.
  - `bringing_another_account_forward_changes_no_appearance_value` (every field of `Resolved`, before and after `BringToFront`).
  - `pick_while_another_account_is_in_front_writes_the_first_accounts_queue`.
  - `remote_theme_change_on_a_non_first_account_changes_nothing`.
  - `moving_an_account_to_the_top_makes_it_the_appearance_account`.
  - `one_account_resolution_unchanged` (the existing appearance tests).
  - `this_account_section_only_with_several`.
  - `other_account_row_is_on_and_disabled_with_the_hint`.
- [ ] **Step 2–4:** implement → PASS → gate. **No existing golden changes.**
- [ ] **Step 5: Commit** `feat: the window's appearance belongs to one account`.

---

## Phase C — across accounts

### Task 24: `fluxer-core` notifications across accounts

**Phase:** C · **Depends on:** 16

**Goal:** spec §7, first three points.
- A notification carries its account.
- With several accounts its title is suffixed `" · {label}"`.
- A click brings that account to the front and opens the message.
- Per-account mutes and notification settings apply per account; the machine's notification preferences apply to all.
- The badge and tray unread are the sum over accounts.

**Files:**
- Modify:
  - `crates/fluxer-core/src/notifications.rs` (the title suffix from `machine.accounts`)
  - `crates/fluxer-core/src/client/event.rs` (`ClientAction::NotificationClicked { key: AccountKey, channel_id: Snowflake, message_id: Snowflake }`, appended)
  - `crates/fluxer-core/src/client/mod.rs` (the click: `BringToFront(key)`, then `UserAction::CloseSettings` if open, then `UserAction::NotificationClicked` to that account)
  - `crates/fluxer-core/src/shell/badge.rs` (sum)
  - README
- Test: `crates/fluxer-core/tests/notifications_accounts.rs`

- [ ] **Step 1: Failing tests.**
  - `message_on_background_account_notifies_with_its_key`.
  - `title_is_suffixed_only_with_several_accounts`: `"general · localhost"`; `notification_text_labelled` asserts the exact title and body strings for the two-world fixture (Decision 18).
  - `click_brings_the_account_forward_at_the_message`.
  - `click_on_colliding_channel_opens_the_right_account`.
  - `mute_on_a_does_not_mute_b`.
  - `machine_notification_switch_silences_all`.
  - `badge_is_the_sum_over_accounts`.
  - `background_mention_raises_window_attention_as_today`.
- [ ] **Step 2–4:** implement → PASS → gate. **No existing golden changes.**
- [ ] **Step 5: Commit** `feat(core): notifications across accounts`.

### Task 25: `fluxer-core` one call for the client

**Phase:** C · **Depends on:** 16

**Goal:** spec §8.
- `machine.voice.owner` is the account whose connection is in a call.
- Joining or answering on another account first sends voice state null on the owner. The join on the new account waits for that leave (no second call at any time), with the existing move feedback.
- Mute, deafen, devices and push-to-talk reach only the owner.
- An incoming DM call rings on any account, naming it with several.
- The rejoin intent records the `AccountKey`.
- The overlay, status API and stream details follow the owner, not the front.

**Files:**
- Modify:
  - `crates/fluxer-core/src/machine/request.rs` (`CallJoined`/`CallLeft` set and clear `owner`; no new variant)
  - `crates/fluxer-core/src/client/mod.rs`: `JoinVoice`, `StartCall` and `AcceptCall` on a non-owner are held. `Client` sends `LeaveVoice` to the owner, and on its `CallLeft` replays the held action to the joining account.
  - `crates/fluxer-core/src/persist.rs` (`VoiceRejoin.account: Option<AccountKey>`, appended field; `None` reads as the first account)
  - `crates/fluxer-core/src/rejoin.rs` (rejoin only on that account's first live `READY`)
  - `crates/fluxer-core/src/overlay/`, `selectors/` `voice_status` (from the owner's `App`, by `ClientView`)
  - `crates/fluxer-core/src/voice/calls.rs` (the ring's account label)
  - README
- Test: `crates/fluxer-core/tests/one_call.rs`

- [ ] **Step 1: Failing tests.**
  - `join_on_b_leaves_a_first_then_joins_b`: effect order is A's op 4 null, then on A's `CallLeft` B's op 4 join.
  - `join_on_b_while_a_connects_ends_with_one_call_on_b`.
  - `never_two_owners`: property over random interleavings of join, leave, accept and disconnect on 3 accounts. `owner` is always `None` or one key, and at most one account's connection is not `Disconnected`.
  - `mute_reaches_only_the_owner`.
  - `mute_during_owner_change_reaches_only_the_new_owner`.
  - `incoming_call_rings_on_any_account_with_label`.
  - `rejoin_records_and_uses_the_account`.
  - `old_rejoin_without_account_uses_the_first`.
  - `overlay_and_status_follow_the_owner_not_the_front`.
  - `per_user_volume_is_per_account`.
- [ ] **Step 2–4:** implement → PASS → gate. **No existing golden changes.**
- [ ] **Step 5: Commit** `feat(core): one call for all accounts`.

### Task 26: `fluxer-core` presence: idle, game, tray status

**Phase:** C · **Depends on:** 16

**Goal:** spec §9, §7.
- Idle is one machine fact sent to every account.
- The detected game is one machine fact; each account sends it or not by its own activity-privacy setting.
- The tray's status choices set every account's status (spec §16 Q2's default).
- The user area's picker sets the front account's only.

**Files:**
- Modify: `crates/fluxer-core/src/{app.rs (machine_changed arms),presence.rs,games/rules.rs,shell/tray.rs}`, `crates/fluxer-core/src/client/mod.rs` (`TrayAction` status → one `UserAction::SetStatus` per account), README
- Test: `crates/fluxer-core/tests/presence_accounts.rs`

- [ ] **Step 1: Failing tests.**
  - `idle_reaches_every_account`.
  - `game_sent_only_by_accounts_that_allow_it`.
  - `instance_without_activities_gets_none` (as today, per account).
  - `tray_status_sets_all_accounts`.
  - `user_area_status_sets_only_the_front`.
  - `streaming_privacy_masks_the_game_on_every_account`.
- [ ] **Step 2–4:** implement → PASS → gate. **No existing golden changes.**
- [ ] **Step 5: Commit** `feat(core): presence across accounts`.

### Task 27: `fluxer-core` links to instances

**Phase:** C · **Depends on:** 16

**Goal:** spec §7, last point.
- A link with no host → front account, as today.
- A link whose origin is a signed-in instance's web app or invite origin (from that account's endpoints) is no longer refused. It goes to the front account if it is on that instance, else to the first account on it.
- A link to an instance with no account opens the add-account flow with that instance and keeps the link until login.
- An invite link inside a message to another signed-in instance goes to that account.

**Files:**
- Modify:
  - `crates/fluxer-core/src/shell/links.rs`: `designates_instance` keeps refusing; `pub fn link_origin(url: &Url) -> Option<url::Origin>`.
  - `crates/fluxer-core/src/shell/instance.rs` (pending link kept per adding)
  - `crates/fluxer-core/src/client/mod.rs` (routing by `Session::endpoints()` origins per account)
  - `crates/fluxer-core/src/invites.rs` (an invite on another account's origin: `MachineRequest::OpenOnInstance(Url)`, appended)
  - README
- Test: `crates/fluxer-core/tests/instance_links.rs`

- [ ] **Step 1: Failing tests.**
  - `hostless_link_goes_to_front`.
  - `link_to_front_instance_stays_in_front`.
  - `link_to_other_signed_in_instance_goes_to_its_first_account`.
  - `link_to_unknown_instance_starts_adding_and_survives_login`.
  - `same_host_other_port_link_is_another_instance`.
  - `invite_in_message_to_other_instance_opens_there`.
  - `link_never_carries_a_token`: the effects contain no `SecretString`.
  - `existing_link_tests_unchanged`.
- [ ] **Step 2–4:** implement → PASS → gate. **No existing golden changes.**
- [ ] **Step 5: Commit** `feat(core): links to any signed-in instance`.

### Task 28: The tray's "Accounts ▸"

**Phase:** C · **Depends on:** 17 · **Crates:** `fluxer-core` (`TrayModel`), then `fluxer-platform` (the tray menus, if a submenu is missing). One menu, two halves.

**Goal:** the third one-account entry point (spec §6.3, §7). The tray's "Accounts ▸" lists the accounts (clicking one brings it to the front) and "Add an account". It is shown also with one account.

**Files:**
- Modify:
  - `crates/fluxer-core/src/shell/tray.rs` (`TrayModel.accounts: Vec<TrayAccount { key: AccountKey, label: String, front: bool }>`; `TrayAction::Account(AccountKey)` and `TrayAction::AddAccount` appended; only `AddAccount` joins `ALL`, which lists data-free actions)
  - `crates/fluxer-platform/src/tray/{linux.rs,windows.rs}`: read first whether both back ends draw submenus; if one does not, add it there and say so in the PR
  - README
- Test: `crates/fluxer-core/src/shell/tray.rs` (unit), `crates/fluxer-platform/tests/tray_menu.rs` (the menu model the back end builds; no tray is shown)

- [ ] **Step 1: Failing tests.**
  - `tray_lists_accounts_and_add`.
  - `tray_account_row_brings_it_forward`.
  - `tray_add_account_starts_adding`.
  - `tray_unread_is_the_sum`.
  - `tray_menu_has_an_accounts_submenu_on_each_backend`.
- [ ] **Step 2–4:** implement → PASS → gate. **No existing golden changes.** The tray has none.
- [ ] **Step 5: Commit** `feat: the tray's Accounts menu`.

### Task 29: `apps/fluxer` the runtime across accounts

**Phase:** C · **Depends on:** 18, 24, 25

**Goal:**
- The voice runtime takes the owner's tokens and sends its op 4 through `links[owner]`.
- A notification click carries the key (`IoEvent::NotificationClicked { key, … }`).
- The video players' allowed origins are `AllowedOrigins::union` over the accounts, and a request for one account's media carries only that account's token.
- A rejected token on one account leaves the others and the call alone.

**Files:**
- Modify: `apps/fluxer/src/{voice_rt.rs,media_rt.rs,runtime.rs (notify worker, IoEvent),machine_rt.rs,dailyuse_rt.rs}`, README
- Test: `apps/fluxer/tests/across_accounts_runtime.rs` (devserver `multi`, two worlds)

- [ ] **Step 1: Failing tests.**
  - `call_on_b_uses_bs_voice_token_and_gateway`.
  - `moving_the_call_from_a_to_b_sends_null_on_a_first`.
  - `notification_click_fronts_the_right_account`.
  - `media_request_of_a_carries_only_as_token`.
  - `players_allow_the_union_of_origins`.
  - `rejected_token_on_b_keeps_a_and_its_call` (the devserver revokes B's session).
  - `second_world_down_does_not_disturb_the_first` (world 2's server dropped).
- [ ] **Step 2–4:** implement → PASS → gate. **No existing golden changes.**
- [ ] **Step 5: Commit** `feat(app): voice, notifications and media across accounts`.

### Task 30: `fluxer-ui` labels across accounts

**Phase:** C · **Depends on:** 20, 24, 25

**Goal:**
- spec §8: the call panel is shown whichever account is in front. When the front is not the owner, it carries the owner's group label, and clicking the channel name brings the owner forward.
- The incoming-call ring names the account.
- The quick switcher draws the "Switch to" rows.

**Files:**
- Modify: `crates/fluxer-ui/src/screens/main/{voice_panel.rs,calls.rs,switcher.rs}`
- Test: `crates/fluxer-ui/tests/labels_across_accounts.rs`. New scenes, Dark and `light_`:
  - `call_panel_other_owner`
  - `incoming_call_other_account`
  - `switcher_switch_to_rows`
- [ ] **Step 1: Failing tests.**
  - `call_panel_visible_when_owner_not_in_front`.
  - `call_panel_label_only_when_owner_not_in_front`.
  - `clicking_the_channel_name_brings_the_owner_forward`.
  - `ring_names_the_account_only_with_several`.
  - `switcher_rows_drawn_after_the_channels`.
  - the scene tests.
- [ ] **Step 2–4:** implement → PASS → gate. **No existing golden changes.**
- [ ] **Step 5: Commit** `feat(ui): call, ring and switcher labels`.

**End of C.**

---

## Phase D — acceptance

### Task 31: `apps/fluxer` the security tests

**Phase:** D · **Depends on:** 18, 29

**Goal:** spec §11 and A10. One test per client kind against the two devserver worlds, which differ in host and port. Each uses the devservers' `RequestLog`: after a full session of both accounts (login, `READY`, open a channel, send a message, upload a file, open an image, play a video, let the URL refresher run once), no entry on either world has `AuthSeen::Foreign` or `AuthSeen::Unknown`, and every `Own(user)` is a user of that world.

**Files:**
- Create: `apps/fluxer/tests/token_origins.rs`
- Modify: `crates/fluxer-devserver/src/http.rs` (a route answering 307 to the other world, and an upload ticket naming the other world's origin, both behind the `multi` scenario's steps). This is a registration-size edit in a second crate, serialised after Task 2's merge.

- [ ] **Step 1: Failing tests.**
  - `token_origin_api`.
  - `token_origin_gateway`.
  - `token_origin_uploads`.
  - `upload_url_on_another_origin_gets_no_token`.
  - `token_origin_media`.
  - `token_origin_image_loader`: the platform `ImageCache` sends no `Authorization` at all.
  - `token_origin_url_refresher`.
  - `redirect_across_origins_drops_the_token`.
  - `same_host_other_port_never_gets_the_token`.
  - `no_token_in_log_or_record_output`: the run's captured log, `--record` output, every `Debug` of the snapshots and the test's own output contain none of the three tokens.
- [ ] **Step 2–4:** implement any fix the tests demand → PASS → gate.
- [ ] **Step 5: Commit** `test: tokens only reach their own instance`.

### Task 32: `apps/fluxer` the acceptance tests

**Phase:** D · **Depends on:** 21, 22, 23, 26, 27, 28, 29, 30

**Goal:** one test per item of spec §3, end to end, in-process, against `DevWorlds` (`multi`), with `MemoryTokenStore` and `Paths::under(tempdir)`. No window, no keyring, no desktop. UI items assert on `ClientSnapshot` and `rail_model`.

**Files:**
- Create: `apps/fluxer/tests/multi_instance_acceptance.rs`
- Test:
  - `acc01_one_account_is_as_before`: `rail_model(snapshot)` has one group with no label and no add button, and `io_baseline` passes. The golden half of A1 is Task 22's `changed_goldens_are_only_the_allowed_ones`.
  - `acc02_add_second_instance_and_second_login`: `other` on world 2 via "Add an account", then `demo2` on world 1. Three groups in the order added, and the first account was never signed out (its gateway generation is unchanged).
  - `acc03_background_message_badges_notifies_and_click_fronts`: a `ChatScript` message on world 2 while account 1 is in front. Its group's unread, the badge sum, one `Notify` with key 2 and the suffixed title; the click makes 2 the front at that message.
  - `acc04_every_screen_works_in_each_account`: for each account, open a channel, a DM, friends, search, a community's settings, user settings and a profile. Each request goes to its own world (`RequestLog`).
  - `acc05_voice_on_b_leaves_a_first_and_panel_stays`.
  - `acc06_sign_out_one_removes_only_its_data`: keyring entry, `accounts/<n>/` in config and cache, record, link.
  - `acc06_sign_out_last_shows_login`.
  - `acc07_instance_down_or_token_rejected_is_isolated`: world 2 stopped (the group shows `Unreachable`, account 1 keeps chatting); world 2 revokes the token (`Rejected`, account 1 untouched).
  - `acc08_restart_restores_accounts_front_and_call`: restart in a call on account 2. All signed in, account 2 in front, the call rejoined on account 2.
  - `acc09_upgrade_from_recorded_one_account_install`: `fixtures/upgrade/one_account`. Signed in with drafts and last channels; the token under `host#id`.
  - `acc10_no_token_anywhere`: reuses Task 31's log search over this whole run.
- [ ] **Step 1:** write the tests; run; fix what fails in the owning crate, as separate commits named after the crate.
- [ ] **Step 2:** gate.
- [ ] **Step 3: Commit** `test: multiple instances acceptance`.

### Task 33: Docs, parity, Charles's checklist, full review

**Phase:** D · **Depends on:** 31, 32

**Files:**
- Create:
  - `docs/acceptance/multi-instance.md`
  - `docs/parity/multi-instance.md` (every new string, with the spec section; the deviations below)
- Modify:
  - `docs/parity/dailyuse.md` (status popout "Switch accounts" → `deviation`: opens the Accounts tab)
  - `docs/parity/shell.md` (tray "Accounts ▸" → `done` with deviation: shown also with one account)
  - `docs/parity/usersettings.md` (Themes "This account" → `deviation`, Decision 11; D22 and row 14 → done)
  - `docs/parity/settings.toml` (the entries' statuses)
  - `docs/parity/README.md`
  - `docs/superpowers/specs/2026-11-11-fluxer-native-program-overview.md` (row 14, renamed by the plan branch, marked built)
  - the READMEs of `fluxer-core` (`Client`, `Machine`, the scope rule), `fluxer-platform` (the layout, the upgrade, `TokenStore`), `fluxer-devserver` (worlds, personas, the request log), `fluxer-ui` (`view_client`, `AccountUi`) and `apps/fluxer` (`MachineRuntime`, `AccountLink`, `AllowedOrigins`, the Preview build)

- [ ] **Deviation entries** (spec §15):
  - one window keeps every account live where the original reloads per account;
  - the rail groups;
  - the Accounts tab;
  - the labels of §6–§8;
  - status popout "Switch accounts" → the Accounts tab;
  - tray "Accounts ▸" built and shown with one account;
  - Themes "This account" per Decision 11;
  - players per account (Decision 7).

  Each cites the spec section or the plan decision.
- [ ] **`docs/acceptance/multi-instance.md`:**
  - what the automated suite covers (Tasks 31, 32, the new scenes);
  - **Charles's checklist** on the Preview build:
    1. install it beside the daily Flaxative; confirm it starts with no account, has its own tray icon, name and update channel, and that the daily one's login and settings are untouched;
    2. sign in to `fluxer.forked.io` twice (two logins), and A2–A9 as steps;
    3. what only he can check:
       - the rail's look with two groups;
       - a real desktop notification from the background account and its click;
       - moving a real call between accounts;
       - restart with a call;
       - on Windows, the Velopack install beside the daily one, the Start-menu entry and the URL handler `flaxative-preview://`;
       - everything the PRs listed for Windows;
  - spec §16 Q1–Q8 with the defaults the build uses;
  - Q8's procedure: the orchestrator runs `upgrade_if_needed` on a copy of his config and cache folders (not the keyring) before the merge and shows the result;
  - the open `question` and `follow-up` issues.
- [ ] **Full review:** one fresh reviewer on the whole `multi-instance` branch against the spec. They:
  - check every row of spec §3 and §11 against its named test;
  - re-run `git diff --name-only origin/textchat...origin/multi-instance -- fixtures/golden` and confirm it lists only Task 22's lists plus added files;
  - grep the diff for `tracing::`, `{:?}` and `dbg!` near `SecretString`, `AccountRecord`, `LoadedAccount` and `ClientSnapshot`;
  - confirm no `fluxer-core` function taking `&App` takes another account (Global Constraints).

  Findings become PR comments; anything deferred becomes a `follow-up` issue linked before merge.
- [ ] `cargo xtask parity-check` green; then the gate.
- [ ] **Commit** `docs: multiple instances and accounts`.
