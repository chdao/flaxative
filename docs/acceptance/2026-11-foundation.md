# Foundation acceptance record (2026-11-11)

The checklist of the Foundation spec §9
(`docs/superpowers/specs/2026-11-11-fluxer-native-foundation-design.md`), with what was
checked, how, and what is still open. Written by Task 26 of
`docs/superpowers/plans/2026-11-11-foundation.md` (issue #26).

**Result: Foundation is not accepted yet.** Three criteria are met as far as they can be
without a person (5, 7, 8); two are not met in the code (3, 9); the others wait for steps
that only Charles can do (his account on the live instance, a Windows desktop, merging and
releasing), which are listed in issue #99. Every gap has a follow-up in the plan's
"Follow-ups" section.

## What was tested

- **Commit:** `23c10ceec5787bd08f11ff47b635b49fa269e473`, which is `origin/foundation`
  plus the reviewed branches of every task of the plan (Tasks 1 to 25; all of them are
  ancestors of that commit). `main` holds no code yet: the task PRs are labelled
  `ready-to-merge` and wait for Charles (CLAUDE.md, "Git").
- **Machine:** Ryzen 9 9950X, CachyOS (Linux 7.3), KDE Plasma on Wayland, Mesa 26.2.6
  (RADV). Whether this is the spec's "reference workstation" is question 6 of #99.
- **By an agent, without credentials:** the automated suite, the devserver, the packaged
  AppImage. The agent never held an account of `fluxer.forked.io` and nothing here was run
  against the live instance or on a Windows desktop.

Legend: **met** = verified here; **met (automated)** = every part is covered by tests
against fixtures, mocks or the devserver, the live check is still Charles's; **open** =
waits for a step in #99; **not met** = the code does not do it.

## Step 1: CI on both runners

The plan asks for `cargo xtask ci` on both runners from `main`. That is not possible before
the stack is merged (#99, step 1). What exists:

| What | Commit | Linux | Windows |
| --- | --- | --- | --- |
| Local, `FLUXER_SCREENSHOT_TESTS=1 cargo xtask ci` | `23c10ce` (the commit above) | green | not run |
| Task 25 branch (Tasks 1 to 22, 24, 25) | `1d91f79` | [run 99](https://git.forked.io/charles/fluxer-native/actions/runs/99), [run 100](https://git.forked.io/charles/fluxer-native/actions/runs/100): success | same runs: success |
| Task 23 branch (notifications) | `c0c5a4e` | [run 83](https://git.forked.io/charles/fluxer-native/actions/runs/83), [run 84](https://git.forked.io/charles/fluxer-native/actions/runs/84): success | same runs: success |

The combination of the two branches has run locally only; the runs of the Task 26 PR are
its first on the runners. On the Windows runner the renderer tests do not run (no
`opengl32.dll`, #93), so "green on Windows" does not yet say that a window opens there.

## Step 2: the criteria

### 1. Login with password and 2FA; token in the keyring; relaunch opens the main screen — open

- Automated: `flaxative-core/tests/session.rs` (`login_happy_path_emits_discover_login_persist_connect`,
  `login_mfa_moves_to_awaiting_totp_then_connects`, `wrong_totp_code_keeps_the_ticket_and_reports_the_error`,
  `captcha_error_shows_message_and_stays_logged_out`), `flaxative-core/tests/persist.rs`
  (`loaded_token_triggers_me_then_connect`, `cached_ready_marks_store_stale_until_live_ready`,
  `rejected_stored_token_clears_token_and_cached_data`), `flaxative-ui/tests/login_view.rs`
  (`login_view_shows_totp_field_when_awaiting_totp`, `login_view_shows_captcha_message`),
  `fluxer-devserver/tests/scenario.rs::mfa_login_completes_with_totp_000000`,
  `apps/flaxative/tests/runtime.rs::runtime_logs_in_against_devserver_and_reaches_ready`.
- The keyring code has only ever run against `keyring-core`'s in-memory store
  (`flaxative-platform`, `secrets` unit tests). Nothing has written to a real Secret Service
  or Credential Manager.
- Packaged AppImage, isolated XDG directories, no session bus: it starts, warns
  `cannot read the session token; starting logged out` and shows the login screen with the
  instance prefilled: `docs/screenshots/acceptance-appimage-login.png`.
- Open: the login itself on `fluxer.forked.io`, and the relaunch (#99, step 3).

### 2. Guild rail, channel list and message view match the Electron app side by side — open

- Automated: `flaxative-ui/tests/theme.rs::layout_constants_match_spec` (72 / 320 / 56 / 264 /
  40 / 12 / 22 px), `fonts_load_and_include_fluxer_sans`, `theme_is_built_from_the_dark_tokens`
  (tokens generated from the fork's CSS by `cargo xtask gen-theme`), and the three golden
  images `fixtures/golden/{login,main-general,settings-appearance}.png`, redrawn and
  compared on every Linux CI run.
- Native side of the comparison: the goldens, the per-task images in `docs/screenshots/`,
  and a capture of the running client (not an offscreen render):
  `docs/screenshots/acceptance-devserver-main.png` (`flaxative --devserver`, 1280x720).
- Open: the Electron side. It needs a logged-in session of the live instance, and
  `docs/screenshots/README.md` keeps Electron images out of the repository, so the plan's
  "side-by-side PNGs in `docs/screenshots/`" are not committed (#99, step 5).

### 3. Messages, edits, deletes, typing within one gateway round-trip; unread and mention badges update — not met

- Met in part, automated: `flaxative-core/tests/messages.rs` (`message_update_merges_and_delete_removes`,
  `typing_indicator_expires_after_10s`, `typing_indicator_ends_with_the_message_and_ignores_myself`,
  `unread_derived_from_last_message_ids`, `own_message_does_not_make_a_channel_unread`,
  `message_create_in_a_channel_that_is_not_loaded_only_moves_the_unread_marker` (Review
  Focus 2), `ack_updates_read_state`), `flaxative-ui/tests/main_model.rs::unread_and_mentions_reach_the_rail_and_the_sidebar`,
  `fluxer-devserver/tests/scenario.rs::scenario_events_arrive_in_order`.
- Seen running: in `acceptance-devserver-main.png` the guild "F" has the unread dot and the
  mention badge "1" 3 s after READY, from the scenario's live `MESSAGE_CREATE`.
- **Not met:** badges go up but never down. Nothing in `flaxative-ui` emits
  `UserAction::MarkRead`, so a channel stays unread after it was opened and read: bug #60.
- Open: the check with a second client on the live instance (#99, step 3).

### 4. Scroll back through 5,000+ messages without jank; jump to present works — open

- Automated: `flaxative-ui/tests/message_list.rs` (`only_visible_rows_are_laid_out` with 1,000
  rows, `prepend_keeps_anchor_row_in_place`, `reach_top_fires_once_per_page`),
  `flaxative-ui/tests/message_view.rs` (`list_builds_only_the_rows_that_show_and_starts_at_the_end`,
  `list_scrolls_asks_for_history_once_and_keeps_its_place_when_it_arrives`,
  `new_message_while_scrolled_up_shows_the_pill_and_a_click_jumps_to_present`),
  `fluxer-devserver/tests/scenario.rs::general_history_paginates_through_120_messages`.
- Open: nothing has held 5,000 messages. The largest history is the devserver's 120, and
  "without jank" has no number. Follow-up #97 (a long-history scenario, a paging test, a
  frame-time measurement).

### 5. Plain-text sending; Markdown renders with the native parser; failures show a retry banner — met (automated)

- `flaxative-core/tests/messages.rs::send_failure_marks_failed_and_retry_resends`,
  `flaxative-ui/tests/message_list.rs::failed_message_offers_retry_with_its_nonce`,
  `flaxative-ui/tests/message_view.rs::sending_while_scrolled_up_goes_to_the_end_and_draws_pending_then_failed`,
  `fluxer-devserver/tests/scenario.rs::sent_message_echoes_the_nonce_and_is_dispatched`,
  `apps/flaxative/tests/runtime.rs::ui_events_fetch_history_and_send_a_message`.
- Markdown: `flaxative-ui/tests/rich_text.rs` (21 tests over the AST of the fork's
  `fluxer_markdown_parser`, among them `hostile_input_never_panics`); message rows use it
  (`screens/main/messages.rs`), visible in `fixtures/golden/main-general.png`.
- Open: sending on the live instance (#99, step 3). Issue #40 (wiring of links and spoilers)
  is still open although the wiring is in the tree; whoever reviews this should close it or
  say what is missing.

### 6. Mentions trigger native notifications on both OSes — open

- Automated: `flaxative-core/tests/notifications.rs` (`mention_in_unselected_channel_notifies`,
  `message_in_selected_focused_channel_does_not_notify`, `dm_notifies_even_without_mention`,
  `notifications_disabled_suppresses`, and nine more), the `notify` unit tests of
  `flaxative-platform`, the notify worker tests of `apps/flaxative`. Window focus reaches the
  store (`flaxative-ui/src/app.rs`, `window_event`).
- Linux: Task 23 showed one notification on KDE Plasma 6 with the example
  (`cargo run -p flaxative-platform --example notify`); nobody clicked it. In this pass the
  client ran without a session bus, so no notification was shown.
- Windows: the toast code has compiled and its tests pass on the runner; no toast was ever
  shown.
- Open: a real mention on both OSes (#99, steps 3 and 4). Known gaps: no avatar icon (#54),
  the window is not raised on click and toasts are attributed to PowerShell on Windows (#55).

### 7. Gateway drop → automatic resume without visible state loss; 4004 → login screen with explanation — met (automated)

- Resume: `fluxer-gateway/tests/machine.rs` (`missing_ack_15s_reconnects_with_resume`,
  `op_7_reconnects_with_resume`, `other_closes_resume`, `invalid_session_true_resumes_after_2500_to_3500_ms`,
  `resumed_dispatch_returns_to_ready`, `reconnect_backoff_caps_at_60s`),
  `fluxer-gateway/tests/connection.rs::server_close_triggers_reconnect_with_resume_payload`;
  zstd failure (Review Focus 4): `undecodable_stream_reconnects_without_compression`.
  State across a new session: `flaxative-core/tests/messages.rs::ready_after_a_reconnect_reloads_open_channels`,
  `flaxative-core/tests/persist.rs::live_ready_replaces_cached_data_instead_of_merging`.
- 4004: `fluxer-gateway/tests/machine.rs::close_4004_is_auth_failed`,
  `flaxative-core/tests/session.rs::gateway_auth_failed_logs_out_and_disconnects`
  (`AuthError::SessionExpired`), which the login screen shows as "Your session has expired.
  Log in again." (`flaxative-ui/tests/login_view.rs::every_auth_error_has_its_own_text`),
  `fluxer-devserver/tests/scenario.rs::gateway_rejects_an_unknown_token_with_4004`.
- Open: a real network drop (#99, step 3).

### 8. Settings skeleton shows every tab and section of the parity list with placeholders — met

- `flaxative-ui/tests/settings_nav.rs::skeleton_covers_every_tab_and_section_of_the_parity_list`
  reads `docs/parity/settings.toml` and fails for a tab or section the skeleton lacks;
  `settings_tabs_in_web_app_order`, `unbuilt_tabs_and_sections_say_which_sub_project_brings_them`.
- `cargo xtask parity-check` (step 5 of `cargo xtask ci`) passes: 119 settings, 1 `done`,
  118 `planned`, each with its owning sub-project.
- `fixtures/golden/settings-appearance.png`, `docs/screenshots/settings-account.png`,
  `docs/screenshots/settings-companion-apps.png`.

### 9. Status API answers on 127.0.0.1:21863 with the Foundation payload; Companion apps settings work — not met

- The server is done and tested on its own: `flaxative-status-api/tests/server.rs` (18 tests:
  `get_hello_with_valid_token`, `wrong_token_403`, `web_origin_403_localhost_ok`,
  `disabled_404`, `ws_sends_hello_then_voice_status_null`, `defaults_match_the_electron_app`, ...).
- The settings panel is done and tested: `flaxative-ui/tests/settings_nav.rs`
  (`companion_apps_toggle_and_connection_url`, `companion_apps_regenerate_changes_token`).
- **Not met:** `apps/flaxative` does not depend on `flaxative-status-api` and never starts the
  server, so nothing listens on port 21863 whatever the toggle says: #58.

### 10. CI green on Linux and Windows; AppImage and Windows exe published as a Forgejo release; cold start under 1 s — open

- CI: see step 1. Green on both runners for the task branches, not yet from `main`.
- Packaging, Linux: `cargo xtask package --target linux` built
  `Fluxer-Native-0.0.0-dev+23c10ceec578-linux-x86_64.AppImage` (14.5 MB) on this machine;
  `--debug-info` exits 0 in 0.06 s and finds the Vulkan adapter; the AppImage opens its
  window (`acceptance-appimage-login.png`). `xtask/tests/package.rs::package_produces_appimage_on_linux`
  runs in CI.
- Packaging, Windows: `package_produces_portable_exe_on_windows` passed on the runner
  (run 99); the launch check inside it is skipped there (#93). Nobody has started the exe
  on a Windows desktop.
- Release: **none published.** `release.yaml` was never dispatched: it publishes a real
  release and tag, and it has to be on the default branch first (#99, step 2).
- Cold start: the plan's `--debug-info --time-startup` does not exist (follow-up #96).
  Measured from outside instead: the client is started in a headless sway (1280x720) and
  one pixel of the screen is polled with `grim` until it changes; the time is from `exec`
  to the first poll that sees the window, so it is an upper bound with about 20 ms of
  polling error.

  | Build | Launch to first frame |
  | --- | --- |
  | AppImage (release, logged out, login screen) | 0.29 s, 0.26 s, 0.26 s |
  | Release binary, not packaged | 0.22 s |
  | Debug build, `--devserver` (login and READY included) | 0.34 s |

  These are warm starts (binary in the page cache) of a logged-out client. A start with a
  stored token adds the keyring read and the cache load before the main screen, which was
  not measured (it needs the live login). With that reservation the 1 s budget holds with
  a wide margin on this machine.

## Step 3: follow-ups

Everything that keeps a criterion from being ticked is listed in the plan under
"Follow-ups", with its issue: #60 and #58 (not met), #96 and #97 (cannot be verified yet),
#54, #55 and #93 (known gaps behind criteria 6 and 10), #98 (a bug found during this pass:
without a display the client panics instead of exiting with status 1), and #99 (Charles's
steps).

## How to repeat the checks of this pass

```sh
export CARGO_TARGET_DIR=~/src/fluxer-native-target/$(basename "$PWD")
FLUXER_SCREENSHOT_TESTS=1 cargo xtask ci
cargo xtask package --target linux --out-dir /tmp/fluxer-dist
/tmp/fluxer-dist/Fluxer-Native-*.AppImage --debug-info
cargo run -p flaxative -- --devserver        # demo session; touches no settings, keyring or cache
```

To run the client without touching your own settings or your desktop (this is how the two
`acceptance-*.png` captures were made): start `WLR_BACKENDS=headless sway` with
`output HEADLESS-1 resolution 1280x720 scale 1`, point `WAYLAND_DISPLAY` at its socket, set
`XDG_CONFIG_HOME`, `XDG_DATA_HOME`, `XDG_CACHE_HOME` and `XDG_STATE_HOME` to an empty
directory, and capture with `grim`.
