# Member cosmetics acceptance (sub-project 21)

Banners behind member-list rows and name fonts (spec
`docs/superpowers/specs/2026-11-25-fluxer-native-member-cosmetics-design.md`, plan
`docs/superpowers/plans/2026-11-25-fluxer-native-member-cosmetics.md`; supersedes #1414, builds
on #1413): what the automated suite covers, the checklist only Charles can run on
`fluxer.forked.io` once the server half is deployed, the open questions Q1–Q12 with the
defaults the build uses, the points left for Charles to decide, and the open issues. Written
by Member cosmetics 35 (#1450). The deviations, the feature list and every new string are in
`docs/parity/member-cosmetics.md`.

**Result: not accepted yet.** Both halves are built and tested without the live instance:
the server half in the fork's in-memory harness, gateway eunit and media-proxy tests, the
client half against the devserver. Nothing here ran against `fluxer.forked.io`, a real
desktop or Windows by hand.

- **Server:** branch `feature/member-cosmetics` of `charles/fluxer` (PR charles/fluxer#26,
  open, not merged, **not deployed**). Images are built and tagged
  `2026.1120.185209-sb.44ef0d5cd` (run 67 of `build-images.yaml`; the moving `:soundboard`
  tag is unchanged). Deploying is Charles's: `.forgejo/DEPLOY-member-cosmetics.md` on that
  branch, steps 1–8.
- **Client:** integration branch `cosmetics` (Member cosmetics 16–34 and `settings` merged in;
  this task's branch adds the docs and the fixes of the full review). It merges into
  `settings` only on Charles's go.

## What was tested

- **Commit:** `origin/cosmetics` at `8a6f0130f` plus this task's branch.
- **By an agent, without credentials:** `FLUXER_SCREENSHOT_TESTS=1 cargo xtask ci` on
  Linux, green: fmt, clippy, deny, core isolation, parity, the tests and the screenshot
  suite. Two limits on that run: the **LiveKit interop step did not run** (it printed
  `skipped (FLUXER_LIVEKIT_TESTS is not 1)`), and the screenshot suite was compared on
  **this desktop's GPU, not on lavapipe**, the renderer the goldens are drawn with. Both
  are covered only by the Forgejo CI Linux job (`.forgejo/workflows/ci.yaml`, which sets
  `FLUXER_LIVEKIT_TESTS=1` and draws on lavapipe): check that job is green on the PR's
  head before counting either as passed. The Windows runner compiles, lints and runs the same suite except the
  headless UI tests and the screenshots (`cfg(not(windows))`, #93); nothing in this
  sub-project has Windows-only code, and no agent ran anything on Windows by hand.
- **The devserver** (`crates/fluxer-devserver/src/cosmetics.rs`, Member cosmetics 18):
  scenarios `cosmetics` (the capability advertised, the instance catalogue with the animated
  "Aurora" and the still "Dunes" and "Tide", the two fixture fonts, Forked's and Second
  Guild's banners, members wearing them), `cosmetics_accounts` (that world, a second login on
  it, and an upstream world beside it), `cosmetics_unsupported` (no capability: what upstream
  and older fork builds look like) and `cosmetics_large` (1,000 members, 200 distinct
  banners). The banners are drawn by the picture generator (`images::nameplate_frames`); the
  fonts are `fixtures/fonts/cosmetics-sans.ttf` (TrueType) and `cosmetics-serif.otf` (CFF),
  OFL-1.1 subsets to Basic Latin. Each world keeps a `RequestLog`.

### By task

| Task | What | Tests |
| --- | --- | --- |
| 16 | Proto types: the member key, `Nameplate`, `CosmeticFont`, the catalogue, `GUILD_NAMEPLATES_UPDATE`, the capability in discovery and `READY`; garbage values read as "none" | `crates/fluxer-proto/tests/cosmetics.rs` |
| 17 | The REST calls of spec §5.4 (no admin route) | `crates/fluxer-api/tests/cosmetics.rs` |
| 18 | Devserver routes, member fields, scenarios, pictures and fonts | `crates/fluxer-devserver/tests/cosmetics.rs` |
| 19 | `Session::member_cosmetics` from discovery and every `READY`, per account; no probe; `ApiRequest::is_cosmetics()` exhaustive | `crates/flaxative-core/tests/cosmetics_capability.rs`: `no_cosmetics_request_without_capability`, `every_cosmetics_request_is_marked`, `every_request_on_a_cosmetics_route_is_marked`, the per-account cases |
| 20 | The store: catalogue at `READY`, community lists when the picker opens (rail order, 4 in flight), `GUILD_NAMEPLATES_UPDATE`, the unknown-font refetch (once a minute on `Machine.clock`), URLs from the media endpoint only, lists and catalogue bounded | `crates/flaxative-core/tests/cosmetics_store.rs` (`catalogue_bounded_to_the_instance_limits` added by this task) |
| 21 | Actions, permissions and error texts: save, everywhere, upload, rename, delete, reset, block | `crates/flaxative-core/tests/cosmetics_actions.rs` |
| 22 | Selectors: row cosmetics, picker sections and fonts, the Banners tab, the blocklist | `crates/flaxative-core/tests/cosmetics_selectors.rs` |
| 23 | The machine-local "Show member name styles" setting | unit tests in `crates/flaxative-core/src/machine/settings.rs`, `crates/flaxative-core/tests/settings_ports.rs`, `cosmetics_selectors.rs` |
| 24 | Member-list viewport tracking and row-level hover | `crates/flaxative-ui/tests/member_list_viewport.rs` |
| 25 | The restricted loader: media hosts only (redirects too), body caps while streaming, the disk cache | `crates/flaxative-platform/tests/restricted_loads.rs`, `apps/flaxative/tests/restricted_loads_origins.rs` |
| 26 | The banner layer: cover from 5:1 anchored right, fade 30 %→70 %, scrim, offline opacity, three-line rows, WCAG contrast over white and black banners | `crates/flaxative-ui/tests/member_list_banners.rs` |
| 27 | Hover animation from the first frame, one at a time, never with reduced motion or unfocused | `crates/flaxative-ui/tests/member_list_banner_hover.rs`: `hover_leave_returns_to_the_still_frame`, `unfocused_window_stops_the_banner_animation` |
| 28 | Client font validation (table rules, family, `fsType`, shaping and rasterising a sample, the "W" advance and x-height, `catch_unwind`, 2 s budget) | `crates/flaxative-platform/tests/cosmetic_fonts.rs`, `cosmetic_fonts_corpus.rs`: `malformed_font_corpus_never_panics_or_overruns` |
| 29 | The font registry (no cap on how many fonts or bytes, asked by Charles 2026-11-27: every font of every account's catalogue loads, a few on their way at a time, the rows shown first; first 12 and 8 MiB, then 48 and 24 MiB; by content hash, family collisions, bundled, fallback and installed families) and the name in the member's font | `crates/flaxative-ui/tests/member_list_fonts.rs`: `every_font_of_two_instances_loads`, `every_visible_row_ends_up_in_its_font`, `server_font_never_reaches_messages_or_popouts` |
| 30 | The picker, "Edit community profile", the Profile "Name style" card; its preview playing an animated banner without a hover | `crates/flaxative-ui/tests/cosmetics_picker.rs`, `cosmetics_picker_preview.rs` |
| 31 | The community Banners tab: grid, upload with the 5:1 crop preview, rename, delete, the count | `crates/flaxative-ui/tests/guild_settings_banners.rs` |
| 32 | "Banners from other communities", "Block this banner here", "Reset banner and font" (on another member only one ranked below the user, as the server's `checkTargetMember`) | `crates/flaxative-ui/tests/cosmetics_moderation.rs`: `reset_shown_with_manage_nicknames_when_member_has_cosmetics` |
| 33 | The "Show member name styles" toggle; the one golden change | `crates/flaxative-ui/tests/settings_accessibility_cosmetics.rs`: `changed_goldens_are_only_settings_accessibility` |
| 34 | The whole client in process against the devserver | `apps/flaxative/tests/member_cosmetics_acceptance.rs` (below) |

### The acceptance tests (Member cosmetics 34)

`apps/flaxative/tests/member_cosmetics_acceptance.rs`: runtime, store, account links, gateway and
REST over loopback against the devserver worlds, `MemoryTokenStore`, `Paths::under(<temp
dir>)`, the fake voice room. The window is played by the test (the member list's banner and
font requests through the real `ImageCache` and its restricted loader).

| Test | What is asserted |
| --- | --- |
| `upstream_server_gets_zero_cosmetics_requests` | Charles's rule: beside an account with member cosmetics, an account on a world without them sees no banner, font, picker entry, Banners tab or moderation row, and its world receives no cosmetics request, API or media (`/cosmetics`, `/nameplates`, `/nameplate-blocklist`, `/members/@me/cosmetics`, `/users/@me/cosmetics`, `/admin/cosmetics`, `nameplates/`, `cosmetic-fonts/`), whatever the account does |
| `wear_a_banner_and_font_and_see_it_on_another_account` | Account 1 saves a banner and a font; account 2 (another login, same community) receives `GUILD_MEMBER_UPDATE` and its member list draws them |
| `everywhere_skips_a_blocking_community` | "Use in all communities" with one community blocking the banner: applied elsewhere, the skipped count shown |
| `community_banner_cleared_when_wearer_leaves_source` | Leaving the source community takes the banner off everywhere (Q2) |
| `moderator_reset_and_block_clear_the_row` | "Reset banner and font" and "Block this banner here" clear the member's row |
| `nameplates_update_refreshes_the_banners_tab` | `GUILD_NAMEPLATES_UPDATE` updates the open Banners tab, with the picker's sheet open as well |
| `scrolling_1000_members_keeps_banners_within_budget` | `cosmetics_large`, scrolled top to bottom in 20 steps: at every step at most 40 still banners decoded, the image budget holds, no animation without hover |
| `cosmetics_urls_never_leave_the_media_host` | Every request the image cache made is on a media host of its account |
| `use_in_all_communities_with_nothing_picked_clears_everywhere` | Today's behaviour of a point for Charles (below, item 3) |
| `a_name_font_draws_a_glyph_no_other_font_has` | Today's behaviour of #1484 (below, item 4) |

### The review focus of the plan, pinned

| Risk | Tests |
| --- | --- |
| 1. An unrelated member write wipes or brings back cosmetics | Server: `nick_and_role_changes_keep_cosmetics` (`CosmeticsRepository.test.ts`), `rejoin_starts_without_cosmetics` (`CosmeticsCleanup.test.ts`) |
| 2. The source community leaks | Server: `no_payload_names_the_source_guild`, `non_member_wear_is_unknown_nameplate_not_forbidden` (`MemberCosmetics.test.ts`), `nameplates_event_goes_only_to_the_owning_guild` (`GuildNameplateRoutes.test.ts`) |
| 3. A hostile or broken font | `malformed_font_corpus_never_panics_or_overruns` (client), `font_validator_refuses_the_corpus` (server, `FontValidator.test.ts`), `server_font_never_reaches_messages_or_popouts` (client; the last-resort fallback gap is #1484) |
| 4. A wearer keeps a banner they may no longer wear | Server: `everywhere_job_rechecks_each_guild_before_writing` (`CosmeticsEverywhere.test.ts`), `wear_after_delete_is_unknown_nameplate` (`CosmeticsCleanup.test.ts`), `block_during_clearing_leaves_no_wearer` (`NameplateBlocklist.test.ts`) |
| 5. A long member list eats memory or animates when it should not | `scrolling_1000_members_keeps_banners_within_budget`, `hover_leave_returns_to_the_still_frame`, `unfocused_window_stops_the_banner_animation` |
| Capability rule | `no_cosmetics_request_without_capability` (core, every account of a `Client`), `upstream_server_gets_zero_cosmetics_requests` (end to end) |

The server tests are the fork's (`fluxer_api/src/api/cosmetics/tests/`, and
`cosmetics_queries_are_planned_by_postgres_kv` in `fluxer_api/src/api/database/tests/` for
the production database backend); they ran in its in-memory harness, not here.

### The new scenes

Each in Dark and in Light (`light_<name>`), in `crates/flaxative-ui/tests/screenshots.rs`, listed
in `COSMETICS_SCREENS` (`crates/flaxative-ui/tests/screenshot_suite.rs`) and described in
`docs/screenshots/README.md`; there is no original to compare with (the web client shows no
cosmetics):

`member_list_banner`, `member_list_banner_offline`, `member_list_banner_activity`,
`member_list_banner_long_name` (26); `member_list_banner_hover` (27);
`member_list_name_font`, `member_list_name_font_fallback`, `member_list_name_font_refused`
(29); `community_profile_sheet`, `cosmetics_picker_banners`, `cosmetics_picker_fonts`,
`settings_profile_name_style` (30); `guild_settings_banners`,
`guild_settings_banner_upload_crop` (31); `guild_settings_moderation_blocked_banners`,
`member_menu_cosmetics` (32).

The only existing golden that changed is `settings_accessibility.png` ("Show member name
styles" under Visual, Task 33). Checked by this task: `git diff --name-status
origin/settings...origin/cosmetics -- fixtures/golden` lists 32 added files and that one
modified file; every scene runs without the capability unless it says otherwise, so the
plain member list, menus and settings are unchanged.

### The whole-branch review's fixes

A last review of the whole branch at `16a431f0b` (capability, hostile-server and UI reviews)
was fixed on `cosfix-core`, `cosfix-ui` and `cosfix-loads`, merged into `cosmetics` with what
they left open:

- **Bounds against a hostile server.** A banner is WebP only, its header at most 640x128
  before a pixel is decoded, a still is its first frame within 1 MiB, an animation at most 150
  frames of at least 20 ms (`crates/flaxative-platform/tests/banner_bounds.rs`,
  `decode_peak_alloc.rs`). Server strings of banners and fonts are capped to the fork's
  limits and stripped of control and bidi characters when read
  (`crates/fluxer-proto/tests/cosmetics.rs`). At most 512 font files per media origin per run
  (`NAME_FONTS_PER_INSTANCE_CEILING`, a safety ceiling no real instance reaches; the
  catalogue keeps at most 512 fonts too), each set of bytes validated once, at most two validations at a time, none after three run
  over the budget (per media origin since the re-check, below) (`font_bounds.rs`). Restricted loads have cache keys of their own and their
  redirects keep the origin (`restricted_loads.rs`).
- **Name fonts.** Validation rasterises every glyph (at most 20,000) with hinting at 16 px
  times 1, 1.25, 1.5 and 2 inside the 2 s budget (each name at its own drawn size since the
  re-check, below). Measured on a Ryzen 9 9950X with the
  machine's fonts under 1 MiB (`crates/flaxative-platform/tests/font_budget.rs`, ignored, fonts
  from `FLUXER_FONT_BUDGET_FONTS`): at most 320 ms in release and 588 ms in debug (Noto Serif,
  3,830 glyphs; Noto Sans 273/503 ms; DejaVu Sans, 6,253 glyphs, 87/92 ms; FreeSans.otf
  131/120 ms), so the budget is kept as it is. Each name is then shaped and rasterised in its
  font off the UI thread before it is drawn in it (`ImageLoader::check_font_text`,
  `LoadedFonts::font_for_name`); a name that fails is drawn in Fluxer Sans, that name only
  (`member_list_fonts.rs` `a_name_is_drawn_in_the_font_only_once_it_passed`,
  `a_name_that_failed_its_check_is_drawn_in_the_default`; end to end through the real cache
  in `member_cosmetics_acceptance.rs`).
- **The crash sentinel.** Before a name font is handed to iced its SHA-256 is written, synced,
  to `name-fonts-in-use` in the cache directory; a window that closes without an error removes
  the file (`apps/flaxative/src/main.rs`, `flaxative::runtime::end_name_fonts_run`, test
  `font_sentinel_run.rs`). After a crash or a kill those fonts are refused for the next run (two in a row since the re-check, below),
  and kept out until a run ends cleanly. The file is per cache directory: the Preview build
  (`flaxative-preview`) and `--devserver` (a scratch directory per process) have their own;
  `--instance` only names the server, not a profile. A second copy on the same data directory
  hands over to the first and exits before it opens the cache; only when the single-instance
  channel is unavailable do two copies share the file, and then one's clean exit removes the
  other's protection (a false refusal or a lost protection, never a crash loop of its own).
- **Confirms.** "Block this banner here" and "Reset banner and font" ask first ("Block this
  banner in this community? …", "Take this member's banner and name font off in this
  community? …"; naming the banner and the member since the re-check, below) and toast the result ("Banner blocked in this community.", "Banner and font
  reset.", or why not). Done, revert on request (below, item 8).
- **The scrim** ends in an 80 px eased gradient instead of a hard edge (`ui/widgets/nameplate.rs`).
  Done, revert on request (below, item 2).
- **The banner upload** checks the picture when it is picked, decodes it off the UI thread, and
  the system's open dialog shows only pictures (`RfdDialogs::pick_filtered`, rfd's
  `add_filter`); the blocked list names and pictures its banners ("Unknown banner"
  otherwise); the picker's result is in its footer.

### The re-check's fixes

A re-check of those fixes (at `3174cc34f`) found the following, fixed on `cosmetics`:

- **Every size in a WebP agrees before a decoder runs.** A VP8 bitstream carries its own size,
  and image-webp allocated its planes from it (about 400 MiB for 16383 x 16383) before it
  compared it with the frame or canvas. Every WebP the client decodes (banners, and avatars,
  emoji, stickers and attachments on the ordinary path, and the upload tray's previews) is
  walked first (`crates/flaxative-platform/src/webp_shape.rs`): the RIFF and every chunk fit in
  the file, each ANMF frame lies within the canvas and holds ALPH + VP8, VP8 or VP8L first,
  every VP8 key frame header and VP8L header declares its frame's size (the canvas's for a
  still), and a VP8 first partition fits in its chunk; anything else is refused for good
  (`ImageCacheError::MalformedWebP`). Peak allocation for a 640x128 canvas with a 64x64 frame
  whose VP8 header says 16383x16383 (still, animated and ordinary paths; also as a VP8X still):
  402,973,207 to 402,974,179 bytes (384 MiB) before, under 20 KiB after; the same with VP8L was already refused by
  image-webp before allocating (under 600 KiB); a simple VP8 file declaring 16383x16383 is
  refused by the banner bounds and the ordinary limits (under 25 KiB)
  (`decode_peak_alloc.rs`). Real encoders' files still decode on every path: libwebp lossy,
  lossless and animated with alpha and offset sub-frames (`fixtures/media/webp`), libvips
  ALPH + VP8, `image`'s lossless, the sample banner (`webp_shapes.rs`). (The walk alone did not
  close this: the second re-check, below, found it and image-webp disagreeing, and the decoder
  is now patched.) GIF and APNG do not have this hole: image reserves each GIF frame against the limits (256 MiB) before allocating
  it, and png checks every fcTL against the IHDR, which the limits bound.
- **The crash sentinel counts ordinary ends as clean, and needs two bad ones.** SIGINT,
  SIGTERM and SIGHUP (logging out or shutting down with the client running, `systemctl --user
  stop`, `kill`) now quit the way the tray's Quit does, so the window closes without an error
  and the sentinel is cleared (`flaxative::runtime::quit_signal`, `apps/flaxative/tests/quit_signals.rs`);
  on Windows the session's end (`WM_ENDSESSION`, which winit does not answer) clears it on a
  hidden window of its own (`flaxative_platform::session_end`; not run here, Windows CI only).
  Each line of `name-fonts-in-use` is now `<hash> <count>`: the runs in a row that ended badly
  with the font in use. A font is held back only at 2, so one power cut or kill hides nothing,
  and a font that crashes the client at every start is out from the third start on; an unclean
  run that did not use a font forgets its count; a bare hash (an older client's line) counts
  once. `record` holds the lock until the file is renamed into place, through a temporary file
  named after the process and a counter; past 256 entries the oldest is dropped (only that font
  loses its protection). The first font held back in a run puts up the toast "Some name fonts
  are off for now: Flaxative did not close properly the last two times it showed them."
  (`crates/flaxative-platform/tests/font_sentinel.rs`, `member_list_fonts.rs`
  `fonts_held_back_after_crashes_are_said_once`). Still as before: a second launch that takes
  over a busy instance reads the old process's live file (a false strike, not a hidden font).
- **Font strikes are per media origin.** A font over the 2 s validation budget once is only
  "slow" (`FONT_SLOW`, not final: a loaded laptop at startup can pass 2 s once) and is tried
  again on the UI's next retry; the same bytes over the budget twice are refused for the run
  and are one strike against the media origin they came from. Three strikes stop that
  origin's fonts for the run (`FONT_SERVER_FONTS_STOPPED`), not every account's; that refusal
  is remembered by URL, never by content hash, so the same bytes from another origin are still
  validated. The two validation threads stay shared by the whole client. Name checks are never
  strikes: a font whose names run over the budget three times has its later names refused
  without running (`crates/flaxative-platform/tests/font_bounds.rs`
  `a_font_over_the_budget_once_is_tried_again_then_refused`,
  `fonts_over_the_budget_stop_only_their_origin`,
  `name_checks_over_the_budget_do_not_stop_fonts`; `cosmetic_fonts` unit test
  `strikes_stop_their_origin_only`). A font file kept on disk that is busy or slow is not
  fetched again in the same load.

- **A busy name check is asked again.** A name check that could not finish for a reason that
  may pass (both validation places held for the whole wait, `FONT_BUSY`, or slow once,
  `FONT_SLOW`) now reaches the UI as a plain error, so it is asked again up to
  `NAME_CHECK_TRIES` (3) times before the name stays in Fluxer Sans; only a final refusal is
  `ImageError::refused` (`font_bounds.rs` `a_name_check_that_may_pass_later_is_not_final`).

- **Each name is checked at the size it is drawn.** The whole-branch fix checked names at 16
  px times 1, 1.25, 1.5 and 2, which is not "every size the client draws": the zoom has 16
  steps (50 to 200 % by 10) and a monitor's factor is whatever the system says (1.75, 2.25,
  any Wayland fraction), so about 8 to 96 px and fractions between, and hinting can branch on
  the size. The list of every size is unbounded, so a name is checked at the window's current
  scale instead: shaped at 16 px on its 20 px line as the member list does, each glyph
  rasterised at 16 px times the zoom times the monitor's factor (the same `f32` iced
  computes), in the 4 horizontal subpixel bins the renderer uses (it truncates the vertical position). When the zoom or the monitor's factor changes, every
  name is drawn in Fluxer Sans until it has passed at the new size (`member_list_fonts.rs`
  `a_name_is_checked_again_when_the_window_scale_changes`; `font_bounds.rs`
  `a_name_is_checked_once_per_font_and_name`). The font validation keeps its four sizes for
  every glyph, a first sieve within its budget. Still not the same: the shaping context
  (the check shapes the name in the face alone; drawn, characters the face lacks go to
  fallback fonts).

- **A late blocklist fetch no longer undoes a save.** The fetch's answer now carries its
  effect id (`ApiResult::NameplateBlocklist { id, .. }`); the store keeps the newest save
  answered per community, and a fetch sent before it (ids come from one monotonic counter)
  is dropped, so the page keeps what the save made the list and the next block adds to that
  (`crates/flaxative-core/tests/cosmetics_actions.rs`
  `a_blocklist_fetch_older_than_an_answered_save_is_dropped`).

- **Server strings in the new places.** A banner whose name has nothing printable once read
  (empty or only spaces after `server_text`) is "Unknown banner" on the picker's tiles and
  the Banners tab's rows too, as on the Moderation page
  (`flaxative_core::selectors::cosmetics::UNKNOWN_BANNER`, `cosmetics_selectors.rs`
  `a_blank_banner_name_is_unknown_banner`). A server's error message that reaches the block,
  reset and Banners toasts and pages (`CosmeticsError::Other`) goes through `server_text` at
  200 characters, and one with nothing printable is the generic error
  (`cosmetics_actions.rs` `server_error_messages_are_capped_and_filtered`). Truncation still
  counts characters, not graphemes (a nit: only a hostile string reaches the cap).

- **Nits.** An answer for a write the store did not send (an unknown effect id) no longer
  says "saved" in the picker nor sets the "everywhere" result (`cosmetics_actions.rs`
  `an_answer_for_an_unknown_write_does_not_say_saved`). The confirms name what they act on:
  "Block the banner “Harbour lights” in this community? …" when a list of the store names
  it (else the words as before), and "Take <member>'s banner and name font off in this
  community? …" with the member's name as the member list shows it, both through
  `server_text` at 64 characters (`cosmetics_moderation.rs`
  `the_confirms_name_the_banner_and_the_member`; no golden shows the confirm). The clipping
  pixel test also covers the list's bottom edge and the top edge at scale 1.25
  (`member_list_banners.rs`
  `a_banner_row_half_out_paints_nothing_past_the_bottom_or_at_a_fractional_scale`; the
  headless harness can draw at a scale). Hover animations are decoded one at a time, and
  one the hover has left (a newer animation was asked for since) is skipped before it is
  decoded, not final (`ImageCacheError::Superseded`; `banner_bounds.rs`
  `an_animation_the_hover_left_is_not_decoded`); a decode already running finishes. Not
  done: the per-banner frame budget stays at 48 MiB (the re-check's suggestion of 16 MiB or
  the display size), and the memory tier still holds a whole animation.

### The second re-check's fixes: the WebP decoder itself

A second re-check (at `3b105276f`) found the walk above and image-webp still disagreeing about
which bytes are image data, so the decoder itself is now fixed and the walk kept as a second
layer:

- **image-webp 0.2.4 is vendored and patched** (`third_party/image-webp`, through
  `[patch.crates-io]`; every change in its `PATCHES.md` with the upstream line):
  a VP8 key frame is compared with the frame's (or canvas's) size before any plane,
  macroblock or partition is allocated, and no partition is larger than the bytes left in its
  chunk; the VP8L meta prefix groups are capped by libwebp's rule (above 1000, or above the
  image's pixels, only the groups the meta image names are kept, the others read and dropped);
  chunks are walked within the RIFF size only, padded, an image chunk overrunning it refused;
  frames are read where that walk found them (0.2.4 stepped without the pad byte after an
  odd-sized ANMF); and one decode (`read_image`, or one `read_frame`) may allocate at most 16
  bytes per canvas pixel plus 4 MiB, charged before each allocation, which is fallible
  (`MemoryLimitExceeded` past it). Upstream's unit tests and the patches' own
  (`src/fluxer_tests.rs`) run in `cargo xtask ci`'s `vendored-tests` step.
- **The loader decodes only what it walked.** `check_webp` returns the walked bytes (up to the
  RIFF end; a simple file's one chunk) and every WebP decode gets only those; the walk follows
  the decoder's rules, so they agree by construction (`crates/flaxative-platform/src/webp_shape.rs`).
  "Copy image" goes through the same decode (`flaxative::desktop_rt::to_png`, it had a decoder of
  its own with a 512 MiB limit). At most four decodes of server images run at once
  (`MAX_CONCURRENT_DECODES`), so a member list of hostile images does not multiply one
  decode's budget (`webp_shapes.rs` `decodes_run_four_at_a_time`).
- **Peaks, measured** (`decode_peak_alloc.rs` `decoder_disagreements_stay_bounded`; still
  banner / animated banner / emoji, KiB; before = image-webp 0.2.4 as published):

  | Layout | Before | After |
  |--------|--------|-------|
  | VP8 chunk just past the RIFF end of a VP8X still | 393,587 / 393,528 / 393,586 | 76 / 18 / 75, refused |
  | ANMF just past the RIFF end | 393,528 / 393,529 / 393,528 | 18 / 18 / 18, refused |
  | odd-sized ANMF, second frame read one byte early | 1,657 / 395,472 / 395,249 | 1,785 / 2,378 / 2,393, decoded (2 frames) |
  | VP8L, 65,536 meta groups, still (0.9 MB file) | 281,905 / 282,258 / 282,698 | 2,706 / 1,890 / 1,774, decoded |
  | the same in an ANMF | 281,522 / 281,778 / 281,138 | 2,402 / 2,081 / 2,202, decoded |
  | the same in a lossless ALPH chunk | 281,474 / 281,861 / 281,602 | 2,274 / 1,763 / 2,018, decoded |
  | VP8L, 5,120 distinct groups named, 640 x 128 | 23,381 each | 5,674 each, refused at the budget |
  | VP8 partition sizes of 16 MiB | 16,753 each | 418 / 378 / 418, refused |

  Bounds asserted: 8 MiB on the banner paths, 16 MiB on the ordinary path for these 640 x 128
  canvases. On the ordinary path the bound grows with the canvas the limits accept (16 bytes
  per pixel, about what an honest decode of that canvas needs: about 11). The fifth layout is
  a valid bitstream no real encoder writes (20 KiB of tables per 16 pixels); it is refused.
- **A deterministic fuzz** (`decode_fuzz_alloc.rs`): the fixtures of `fixtures/media/webp`
  mutated 3,000 times from a fixed seed (bit flips, size fields, duplicated chunks,
  truncation), on all three paths: no panic, no decode over the budget of the canvas it
  declares (largest peak 10 MiB). The published decoder fails it once (mutation 1297, one
  flipped bit: 9,969 KiB against a bound of 4,216 KiB, on the ordinary and animated paths).
- **False refusals the walk had, decided on real files** (`webp_shapes.rs`
  `files_the_decoder_reads_are_not_refused_by_the_walk`): a simple lossy file whose RIFF size
  is larger than the file or 0 now decodes (the decoder ignores it, so the walk reads the one
  chunk); a last EXIF chunk whose size runs past the RIFF end decodes (it ends the walk, as the
  decoder keeps it cut), while an image chunk doing so is still refused; an XMP sub-chunk after
  an ANMF's bitstream that runs past the ANMF decodes (the decoder never reads it); bytes
  after the RIFF end are not decoded at all.

### The second re-check's font fixes

A second re-check (at `3b105276f`, should-fix 4 to 6) found the following in the name fonts,
fixed on `cosmetics`:

- **The crash sentinel counts media origins, and keeps what it held back.** A server could
  evade it by serving its bad font with one changed byte under a new URL every session (a new
  hash every run, none counted twice), and a font that always crashes came back every third
  start (a clean run in which it was held back removed the file). Now each line of
  `name-fonts-in-use` is a key with a count: a font's SHA-256, or `origin` and the SHA-256 of
  the font's media origin (`Url::origin`'s serialisation; no URL or host in the clear). A font
  is held back when its own key or its origin's is. For one key:

  | At the start of a run the key has | This run | At the end of the run |
  |---|---|---|
  | no entry | uses it | count 1 (written, synced, when it is used) |
  | count 1 | uses it | count 2 (written when it is used) |
  | count 1, or 2 and more | does not use it (held back or not asked for) | an unclean end: unchanged |
  | count 1 | does not use it | a clean end: unchanged |
  | any, used this run | | a clean end: the entry is removed (superseded by the third re-check's table below: one clean end no longer removes it) |
  | count 2 or more | **held back** (`FONT_CRASHED_LAST_RUN`) | a clean end: one more clean run held back (`<hash> 2 <runs> <level>`) |
  | held back for 4 × 2^level clean runs (4, 8, ... 256) | | released on probation: count 1, level + 1 |

  So an origin whose fonts were in use at two unclean ends (with no clean end with them in use
  between) has all its name fonts held back, whatever their hashes; a count is not reset by a
  run that did not use the key, so a font served every other session is caught too; and a
  font that always crashes the client crashes it at starts 1, 2, 7, 16, 33, 66, ... (one more
  unclean end on probation holds it back again, for twice as long), never every third start.
  The cost: a font held back after two unrelated bad exits stays out for four clean runs.
  The file keeps at most 256 fonts and 64 origins, dropping the oldest entry not held back
  first. Each row: `crates/flaxative-platform/tests/font_sentinel.rs`
  `the_state_table_row_by_row`, `an_origin_counts_its_fonts_unclean_ends`,
  `rotating_hashes_hold_back_their_origin`, `an_unclean_run_without_the_font_keeps_its_count`,
  `a_font_that_always_crashes_comes_back_ever_more_rarely`,
  `a_bad_exit_while_held_back_keeps_the_font_out`; through `main`'s end of run,
  `apps/flaxative/tests/font_sentinel_run.rs`. End to end, `apps/flaxative/tests/quit_signals.rs`
  now runs a runtime against the dev server under `main`'s own supervisor
  (`flaxative::runtime::supervise`, moved out of `main.rs` for this), sends SIGTERM, and checks
  that the supervisor shuts the runtime down and the end of the run is counted as clean in the
  sentinel. Not run there: the window itself (`flaxative_ui::run` needs a display; it returns once
  the runtime's snapshots end). Still open: on Windows `session_end` counts a sign-out during
  a hung UI thread as clean; a Linux logout whose compositor goes before SIGTERM arrives may
  end the window with an error (unclean); an instance with several media origins of its own
  is counted per origin.

- **A name is checked with both shapings the renderer uses.** iced draws text with
  `Shaping::Auto` (the workspace enables neither `basic-shaping` nor `advanced-shaping`),
  which `iced_graphics` 0.14 maps to cosmic-text's `Basic` for an ASCII name (a cmap lookup
  per character, no GSUB or GPOS) and `Advanced` otherwise; the check shaped with `Advanced`
  only, so a font whose always-on GSUB swaps every letter for a decoy had only the decoys
  checked while an ASCII name was drawn with the cmap's glyphs. The name check now shapes the
  name both ways and rasterises every glyph of either (each distinct cache key once)
  (`crates/flaxative-platform/src/cosmetic_fonts.rs` unit test
  `a_name_is_checked_with_both_shapings`: a `ccmp` single substitution A → B built into the
  fixture font's GSUB; before, only the decoy was rasterised). Still open (re-check 5.3): the
  check shapes in the face alone, so runs split differently around characters the face lacks.

- **A name is drawn in its font only once it passed at every monitor factor seen.** iced
  applies a new monitor factor to the viewport and redraws when winit reports it, before the
  `Rescaled` message reaches the application, so at least one frame was drawn at the new size
  with the names checked at the old one; and at window open the factor was taken as 1 until
  `window::scale_factor` answered. Now `LoadedFonts` keeps the zoom and every monitor factor
  reported this run (at most 8, the current one last; `set_window_scale`, called at the top of
  each image refresh and again in the `Rescaled` handler), and a name is drawn in its font only
  once it passed at the zoom times each of them; before any factor is known, the default font.
  The shell asks for each missing size, the current factor's first. So moving between
  monitors seen before never draws an unchecked size; a factor never seen before still is drawn
  for the frames before its `Rescaled` with the names checked at the others (the window cannot
  know a factor before winit reports it), and the names wait for their checks from the first
  frame after it (`crates/flaxative-ui/tests/window_zoom.rs`
  `the_first_frame_after_a_rescale_draws_only_names_checked_at_that_factor`, through the shell's
  own `update`; `member_list_fonts.rs` `a_name_is_checked_again_when_the_window_scale_changes`).
  The full font validation's four sizes (16 px times 1, 1.25, 1.5, 2) remain the sieve for the
  common factors at 100 %.

### The third re-check's fixes: the ordinary path, measured

A third re-check (at `cd26d164f`, `review-cos-final/recheck3.md`) closed the banner must-fix
and found one must-fix on the ordinary path (finding 1), a regression on honest files
(finding 2), the last VP8 partition read before it was charged (finding 3) and a way around the
font sentinel (finding 4). Its tests, written with builders of its own from RFC 9649 and RFC
6386, are adopted as the acceptance criteria (`crates/flaxative-platform/tests/webp_decode_bounds.rs`
and `tests/independent_webp/`; honest corpus `fixtures/media/webp/honest`, libwebp through
ffmpeg, `generate.sh`).

- **Every server image has a kind, and a header over its kind is refused before decoding**
  (`crates/flaxative-platform/src/decode_pool.rs`, `DecodeKind`; `ImageCacheError::CanvasTooLarge`,
  final). `ImageCache::get` reads the kind from the URL the client built
  (`DecodeKind::of_url`): the `width`/`height` box, else the asset path, else a Twemoji SVG,
  else "unsized". A URL the server wrote can only lower its own picture's cap. Every caller of
  the ordinary decode, what it asks for, and its cap:

  | Kind (cap) | Callers | What the client asks (`flaxative-core` `media_urls.rs`) | What the proxy serves at most (fork, `fluxer_media_proxy/src/constants.rs` `dims_for`, `server/stored/mod.rs`) |
  |---|---|---|---|
  | Icon (1024) | user, member and DM avatars everywhere (member list, messages, calls, popouts, overlay), guild icons, group DM icons, notification icons (`avatars/…png?size=128`) | `snap_icon_image_size`: 128 to 1024 | Avatar, GuildIcon: 1024 (`Fit`; the original only when it is no larger) |
  | Banner (2400) | profile banners, member banners, guild banners in the sidebar | `snap_wide_asset_image_size`: 480 to 2048 | Banner, Splash, EmbedSplash: 2400 |
  | Emoji (512) | custom emoji (128, jumbo 240), stickers (160 or 320), Twemoji (an SVG, never rasterised here; a raster in its place is decoded as an emoji), role icons (not requested today) | 16 to 320 | Emoji, Sticker, RoleIcon: 512 (`Cover`) |
  | Badge (4096) | profile badges on the media host (`custom-badges/`) | the server's URL | Branding: 4096 |
  | Boxed (2048) | attachments (box ≤ 550 x 350 x 2, 1280), embeds (≤ 432 x 450 x 2, 1024), the media viewer (fitted in 2048, `media_viewer::MAX_REQUEST`), forum cards (96, 480), the expression picker's stickers | `width` and `height`, snapped up the ladder | within the box (`Fit`; the original only when it fits) |
  | Unsized (4096) | server URLs loaded as they are: favourite memes (the attachment's original), the GIF picker's previews, embeds' author and footer icons, badges elsewhere | nothing | the original (4096 is the proxy's largest asset size) |
  | Original (16384) | "Copy image" (`decode_server_still`, the proxy's original, then the attachment's), the upload tray's previews (local files) | the original | `MAX_MEDIA_IMAGE_DIMENSION_DEFAULT`, 16384 |

  The media viewer does not receive full-size originals: it asks the proxy for a picture fitted
  in 2048 x 2048, so it is Boxed; the only 16384 decodes are "Copy image" and the upload
  previews. No signature of the loader API changed (`ImageLoader::load`, `Images::request` take
  a URL as before); `decode_server_still` and `thumbnail` decode as Original.
- **image-webp gets its memory limit.** `image`'s WebP wrapper passes no limit to image-webp,
  so WebP is decoded through image-webp directly (`images.rs` `webp_still`, `webp_frames`) with
  `set_memory_limit` on every decode: the pixel buffers' budget is min(16 bytes per canvas
  pixel + 4 MiB, what the pool has left for it beside the decode's other buffers).
- **Prefix codes and transforms have a budget of their own**: 1 byte per canvas pixel + 4 MiB
  (`third_party/image-webp` `Budget::for_codes`; an honest file needed at most 0.5 B/px), apart
  from the pixel buffers'.
- **Decodes are weighted by bytes.** Each decode reserves its cost from one pool of 512 MiB
  (`DECODE_POOL_BYTES`) before it starts, from its header: the decoder's two budgets, its output
  (3 or 4 B/px), the RGBA conversion of an RGB output, and for an animation the frames kept
  (≤ 48 MiB), the decoder's canvas and one frame more (`Cost::webp`; other formats: twice the
  output, the conversion, the frames, `Cost::other`). It waits while the pool is short; one
  larger than the whole pool is refused (`ImageCacheError::DecodeTooCostly`, final). The four
  slots stay on top. An Icon decode reserves 29 to 88 MiB, an Original one up to the pool:
  about 4800 x 4800 with alpha at most.
- **Measured** (counting allocator; before = `cd26d164f`, ordinary path; after = each kind):

  | File | Before | After |
  |---|---|---|
  | VP8L 16383 x 5461, 65,536 deep groups (4.8 MB) | 1,624.67 MiB, `MemoryLimitExceeded` | 0.00 MiB on every kind: over the canvas, or over the pool as an Original (720 MB) |
  | VP8L 8192 x 8192, 65,536 groups (4.8 MB) | 1,283.62 MiB | 0.00 MiB on every kind but Original; Original 323.62 MiB, `MemoryLimitExceeded` |
  | VP8L 16383 x 5461, single-symbol codes (40 B) | 597.26 MiB, decodes | 0.00 MiB: over the canvas, or over the pool |
  | VP8 16383 x 5461 all-skip (150 KB) | 597.26 MiB, decodes | 0.00 MiB: over the canvas, or over the pool |
  | VP8L 8192 x 8192 uniform (40 B) | 256.00 MiB | 0.00 MiB but Original (256.00 MiB, decodes) |
  | VP8L 1024 x 1024, 65,536 groups | 23.62 MiB | 4.38 MiB, refused at the code budget |
  | VP8L 4096 x 4096, 16,384 kept deep groups (1.2 MB), decoder alone | up to 260 MiB (its pixel budget) | 19.90 MiB, refused at the code budget |
  | 64 x 64 VP8, 30 MiB last partition (finding 3) | 32.01 MiB against a 4.06 MiB budget | 0.01 MiB, refused |
  | 8 threads of the hostile set (the "f:" files and the 4.8 MB one), process peak | 4,583 MiB (re-check: 6,488 for 8 x the 4.8 MB file) | 323.62 MiB (bound asserted: 700 MiB); at most 512 MiB reserved at once |
  | 1,500 seeded mutations of the honest corpus and the hostile layouts, all paths | | 0 panics, worst 39.38 MiB |

  Every layout of re-checks 1 to 3 stays within its path's bound on every kind
  (`hostile_layouts_stay_within_their_paths_bounds`: the kind's largest reservation, or 49 MiB
  on the banner paths).
- **Finding 2, the honest-file regression, and finding 3** (`third_party/image-webp/PATCHES.md`
  a, b, d): the last VP8 partition is read straight into one buffer charged once before it is
  allocated (it was read uncharged, then charged twice), and the lossless alpha's 4 B/px decode
  buffer is refunded once the plane is extracted (`Budget::refund`, only for a buffer already
  dropped). ffmpeg's 2-frame q100 lossy-with-alpha animations of 3072 x 3072 (10.7 MB) and
  4096 x 4096 (19.1 MB), refused before (`frame 0: MemoryLimitExceeded`), decode at 8.00 bytes
  per canvas pixel (72 and 128 MiB; `large_honest_lossy_alpha_animations_decode`, with
  `FLUXER_WEBP_LARGE_HONEST=1`); always on, a built 2048 x 2048 frame of the same shape
  (`a_large_lossy_alpha_frame_decodes`, 32.00 MiB).
- **Honest files, measured by the re-check** (111 files: libwebp through ffmpeg at 64², 640 x
  128, 1024², 4096², 8192²; q50, q90, q75 + alpha, lossless, lossless + alpha, m6; four
  photographs; animations of 10 to 151 frames). The decoder's own peak is one `read_image` or
  `read_frame` without the output; the platform's is the whole decode:

  | Kind | Decoder's own peak (B per canvas pixel) | Platform path, whole decode incl. output and RGB→RGBA (B/px) |
  |---|---|---|
  | lossy still, q50/q90/q100 | 1.65–3.4 (large), 3.2–4.7 at 64² | 7.0 |
  | lossy + alpha still | 6.5 | 10.5 |
  | lossless still, no alpha | 4.0–4.7 (large), 5–7.1 at 640 x 128, 7.9–14.7 at 64² (fixed costs, at most 60 KB) | 7.0–7.4 (large), up to 17.7 at 64² |
  | lossless still with alpha | 0.01–0.5 (large), 1.1–3.6 at 640 x 128, 2.9–9 at 64² | 4.0–6.3, up to 12.9 at 64² |
  | animation frame: lossy / lossy + alpha / lossless | 7.0 / 7.97–8.0 / 8.0–8.41 | 150 frames of 640 x 128: 47.5–47.7 MiB (the frames kept) |
  | largest absolute | testsrc2 8192² q75alpha: 416 MiB | 672 MiB on the ordinary path (now refused: over the pool, and over every kind but Original) |

  Pixels: all 108 compared files were identical to the published 0.2.4's. The 30 committed
  ones are compared on every CI run (`vendored-tests`,
  `honest_files_decode_as_the_published_decoder`) against digests recorded from the published
  crate by `tools/webp-published-digests` (its own workspace, the crates.io package; no second
  copy in the tree): `cargo run --offline --manifest-path tools/webp-published-digests/Cargo.toml
  -- fixtures/media/webp/honest > fixtures/media/webp/honest/digests.txt`. Every committed file
  decodes on every path whose canvas it fits (`honest_files_decode_on_their_paths`).
- **A simple VP8L 16384 pixels wide or high** read as 0 (upstream's `decoder.rs:437`); it is
  that size now (PATCHES.md e).
- **The font sentinel no longer forgets on one clean run** (finding 4). A clean end takes back
  only the count its run was given and adds one to the key's clean streak; the key is forgotten
  after 3 clean runs in a row with it in use (`FontSentinel::FORGET_AFTER`), its level kept
  until then. For one key, count `c`, streak `s` (this replaces the table above):

  | At the start of a run the key has | This run | At the end of the run |
  |---|---|---|
  | no entry | uses it | `c` 1, `s` 0 (written, synced, when it is used); a clean end: `c` 0, `s` 1 |
  | `c` < 2, streak `s` | uses it | `c` + 1, `s` 0 when it is used; a clean end: `c`, `s` + 1, removed when `s` + 1 = 3 |
  | `c` < 2 | does not use it | unchanged, whatever the end |
  | `c` ≥ 2 | **held back** (`FONT_CRASHED_LAST_RUN`) | an unclean end: unchanged; a clean end: one more clean run held back |
  | held back for 4 × 2^level clean runs | | released on probation: `c` 1, `s` 0, level + 1 |

  Two unclean ends fewer than three clean runs apart hold the key back whatever comes between,
  so any alternation of crashing and clean sessions reaches the threshold: over 40 sessions
  alternating a crash and a clean run, with the same font (the crash in the name text) or a new
  font each time (the origin's key), the client crashes at starts 1, 3, 9, 19, 37
  (`font_sentinel.rs` `alternating_name_texts_cannot_crash_every_other_start`,
  `alternating_sessions_with_new_fonts_cannot_crash_every_other_start`,
  `unclean_ends_closer_than_forget_after_are_always_held_back`, `the_state_table_row_by_row`).
  At most one start in four can crash for long. The cost: after one unrelated bad exit, a
  second within the next three clean runs with the font in use holds it back. The loader also
  records a font before it validates it and validates none held back
  (`a_font_is_recorded_before_it_is_validated`): a font that ends the process while it is
  validated is counted, and name checks only run on fonts already recorded.
- **Left as follow-ups** (not fixed this round): the memory tier copies each decoded image
  (`ImageCache::get`, `Arc::unwrap_or_clone`), so a 47.5 MiB animation costs 95 MiB; an
  animation over 48 MiB shows as a still; a monitor factor never seen is drawn before its
  `Rescaled`, and a ninth monitor pushes the oldest factor out; valid but unusual VP8L layouts
  (1,000 deep groups in a 64 x 64 picture) are refused; favourite memes, GIF previews and embed
  icons are loaded without a box (Unsized, 4096) and could ask the proxy for one; the UI's own
  copies and GPU uploads of large pictures are not measured.

### What the automated run cannot show

- Anything against the real server: its Postgres key-value backend, its media proxy's
  conversion of real uploads (GIF, APNG, WebP, the 8 s and 150-frame caps), real fonts
  uploaded on the admin panel.
- How a banner and a name font look at the owner's scale, theme and monitor, and how the
  hover animation feels.
- Windows beyond what its runner runs (fonts installed there, the system's font fallback,
  a scale factor above 1).
- The admin panel's "Cosmetics" page and guild "Banners" tab (server-rendered, the fork's
  `fluxer_admin`).

## Charles's checklist

### Before the server deploy (today's `fluxer.forked.io`)

The server does not advertise `member_cosmetics`, so the client must look and behave exactly as
before. On a build of `cosmetics` (or of `settings` once merged):

- [ ] The member list, the guild menu, a member's menu, Community settings and Settings →
      Profile look as before: no "Edit community profile", no Banners tab, no "Banners from
      other communities", no "Block this banner here" or "Reset banner and font", no "Name
      style" card.
- [ ] Settings → Accessibility → Visual has "Show member name styles" (on). That is the only
      visible change; it does nothing yet.
- [ ] No cosmetics request reaches the server: in the API's or the ingress's access log for
      your client's address, nothing under `/cosmetics`, `/nameplates`,
      `/nameplate-blocklist`, `/members/@me/cosmetics`, `/users/@me/cosmetics` or
      `/admin/cosmetics`, and no media request under `nameplates/` or `cosmetic-fonts/`.

### Deploy

Follow `.forgejo/DEPLOY-member-cosmetics.md` on `feature/member-cosmetics` (merge or deploy the
tag `2026.1120.185209-sb.44ef0d5cd`, back up, patch the manifests, pin, apply, upgrade, check).
Afterwards `https://fluxer.forked.io/.well-known/fluxer` has `"member_cosmetics": true` under
`features`. Restart the client (or wait for its next `READY`): the cosmetics UI appears.

### After the deploy

Two accounts of your own (A and B) in two communities (C1, C2), a moderator role in C2 for A.

- [ ] **Admin panel, instance banner.** On the admin panel's "Cosmetics" page, upload an
      animated banner (a GIF or APNG of a few seconds) and a still one. They appear in the
      table with a preview.
- [ ] **Community banner.** In Flaxative, Community settings of C1 → Banners: "Upload banner",
      pick a wide picture: the 5:1 crop preview ("Cut to 5:1 from the middle, as members will
      see it."), a name, "Upload". It appears in the grid with "Uploaded by" and "Worn by 0".
- [ ] **Wear both.** C1's menu → "Edit community profile": "Name banner" shows "None",
      "Instance" and "C1". Click a banner: both sample rows (Dark and Light) show it at once;
      an animated one plays there, looping, without pointing at it (still with "Reduce
      motion" on or the window unfocused), and stops when the sheet closes.
      "Save": "Saved.", your row in C1's member list shows it, still, faded in from the right
      behind a scrim. In C2, wear the community banner of C1.
- [ ] **"Use in all my communities".** Settings → Profile → "Name style": pick the instance
      banner, "Use in all my communities": "Applied in N communities." (and, when one blocks
      the banner, "1 community blocks this banner and was skipped."). Every community's
      member list shows it on your row.
- [ ] **On a second account.** Signed in as B (another window, or the second account in the
      rail): A's row shows the banner and font in each shared community; B's own row shows
      nothing.
- [ ] **Hover.** Point at A's row: an animated banner plays from its first frame; move the
      pointer away: it returns to the still frame. Only one row animates at a time. With
      Settings → Accessibility → "Reduce motion" on, or the window unfocused, nothing
      animates. "Automatically play GIFs" does not make banners play.
- [ ] **A font with an accented name.** Upload a font on the admin panel (static TTF or OTF,
      ≤ 1 MiB, licence, URL and attribution). Wear it; set a nickname with an accent (for
      example "Zoé"). The name is drawn in the font; a character the font lacks falls back to
      Fluxer Sans. In messages, mentions, the profile popout and autocomplete the name stays in
      Fluxer Sans.
- [ ] **Light theme.** Switch to Light: the scrim is lighter, the name readable over a very
      light and a very dark banner.
- [ ] **Offline member.** A member wearing a banner goes offline: the whole row, banner
      included, is dimmed like other offline rows.
- [ ] **Block as moderator.** As A in C2, right-click a member wearing a banner from elsewhere
      → "Block this banner here": a confirm asks first; "Block banner": the toast "Banner
      blocked in this community." and the banner leaves their row in C2 (only there). Community
      settings → Moderation → "Banners from other communities" lists it; "Remove" unblocks.
      Wearing it again in C2 says "This community blocks this banner."
- [ ] **Reset as moderator.** Right-click a member ranked below you → "Reset banner and font":
      a confirm asks first; "Reset": the toast "Banner and font reset." and their row is plain
      again in C2. On the owner or a member above you the row is not
      offered.
- [ ] **Leave the source community.** As B wearing C1's banner in C2, leave C1: the banner
      disappears from B's row in C2 (and everywhere else).
- [ ] **Settings → Accessibility off.** "Show member name styles" off: no banner and no name
      font anywhere on this machine; on again: they come back.
- [ ] **Streamer mode.** Banners and fonts stay visible (they are not personal information).
- [ ] **Crash sentinel.** With a name font shown, kill the client (`kill -9` its pid): the cache
      directory (`~/.cache/flaxative/`) holds `name-fonts-in-use`; on the next start the name
      is still in its font. Kill it again with the font shown: on the start after that, that
      member's name is in Fluxer Sans and a toast says some name fonts are off for now (every
      name font of that media host, since the second re-check); quit normally, four times:
      the font stays off, and is back on the fifth start. `kill` (SIGTERM) or logging out
      with the client running counts as a normal quit.

### Windows

- [ ] The same checks on Windows (at least wear, hover, font, Light, accessibility off), with
      the display scaled to 150 %: banners sharp (the 640 px picture), the name font drawn.

## Q1–Q12: the defaults the build uses

All twelve were approved at their defaults by Charles on 2026-11-25 (spec §11).

| Q | Question | Default built |
| --- | --- | --- |
| Q1 | Where the instance admin manages banners and fonts first | The server's admin panel (`fluxer_admin` "Cosmetics" page; the fork now builds the admin image). No Flaxative "Instance" section yet (#1493) |
| Q2 | A community banner when its wearer leaves that community | Taken off every community where they wear it |
| Q3 | Fonts at runtime from the server, or bundled | Server-hosted, instance-only, static TTF/OTF only, validated on both sides |
| Q4 | Limits | 20 banners per community, 4 MiB upload (the server raises it to 8 MiB, 2026-11-28; the client reads `upload_max_bytes`), 1.5 MiB stored (5 MiB since 2026-11-28: the client takes an animation of up to 5 MiB, `NAMEPLATE_MAX_BYTES`, and a still of up to 1.5 MiB, `NAMEPLATE_STILL_MAX_BYTES`), 8 s and 150 frames, 200 instance banners, 24 fonts of ≤ 1 MiB |
| Q5 | "Set everywhere" for communities joined later | No: current communities only (#1496) |
| Q6 | Where else the name font shows | The member list only (and the picker that previews it) |
| Q7 | What a community can do about banners from elsewhere | Reset (`MANAGE_NICKNAMES`) and per-banner block (`MANAGE_GUILD`); no new permission bit; the "Allow banners from other communities" switch is not built (#1494) |
| Q8 | Who may upload community banners | `CREATE_EXPRESSIONS` (rename and delete: the creator, or `MANAGE_EXPRESSIONS`) |
| Q9 | Who sees where a banner comes from | Only the wearer (picker) and admins; payloads, events and media paths carry no source community |
| Q10 | Crop | Centre crop to 5:1, with a preview at upload |
| Q11 | Look | Fade from 30 % to 70 % of the row width; dimmed with offline members; shown in streamer mode |
| Q12 | "Show member name styles" | On by default |

## For Charles to decide

Built as described. Items 2 and 8 were changed by the whole-branch review and are marked "done,
revert on request"; the others are as Member cosmetics 35 left them, plus two new questions
(9, 10).

1. **The Dark scrim is at 65 %, not the spec's 55 %** (`SCRIM_ALPHA_DARK = 0.65`,
   `crates/flaxative-ui/src/widgets/nameplate.rs`): at 55 % `text_chat` over a pure white banner
   falls below WCAG 4.5:1, which the spec's own contrast test requires. Light is 70 % as
   specified.
2. **The scrim's hard right edge on three-line rows.** Done, revert on request: the scrim now
   ends in a horizontal gradient after the longest line instead of a straight vertical edge
   (whole-branch review; since 2026-11-27 an 80 px eased one, and the same scrim for every
   row, as on Discord). Screenshots `member_list_banner_activity`,
   `member_list_banner`.
3. **"Use in all communities" with nothing worn and nothing picked clears every community.**
   The button sends the picker's current choice ("None" for both), which removes any banner
   and font in every community. Test `use_in_all_communities_with_nothing_picked_clears_everywhere`
   pins today's behaviour; the alternative is to disable the button while nothing is picked.
   Since the whole-branch review, "Save" and the Profile card's "Use in all my communities"
   are disabled while nothing is picked (on the Profile card nothing is worn, so that is the
   alternative already); the community picker's "Use in all communities" still sends what it
   shows, "None" included.
4. **#1484: a loaded name font is cosmic-text's last-resort glyph fallback.** For a character
   no bundled, fallback-list or system font has, iced's single font system tries every face it
   holds, a name font among them, so such a character in a message could be drawn in a
   member's name font. Test `a_name_font_draws_a_glyph_no_other_font_has` pins today's
   behaviour.
5. **#1486: parity owner 15 was used for both "voice messages" and member cosmetics.**
   Decided 2026-12-03: member cosmetics is sub-project 21 (overview, `settings.toml`,
   `docs/parity/member-cosmetics.md`); 15 stays Voice messages.
6. **The per-community banner list is capped at 200 in the client** (`GUILD_LIST_MAX`), the
   fork's largest banner set (`MAX_INSTANCE_NAMEPLATES`), not the per-community default 20:
   an admin may raise `max_guild_nameplates` for a community. This task also caps the
   instance catalogue at 200 banners (`CATALOGUE_NAMEPLATES_MAX`), the fork's constant. Its
   fonts were capped at 24 (`MAX_INSTANCE_FONTS`) until 2026-11-27; now every font is kept, up
   to the safety ceiling `NAME_FONTS_PER_INSTANCE_CEILING` (512), so that Charles may raise
   the server's font limit.
7. **"Reset banner and font" respects role rank** (checked by this task; note on #1447): the
   row is offered on another member only when the user outranks them
   (`perms::can_manage_target`, the server's `checkTargetMember`), never on the owner; the
   owner may reset anyone. Test `reset_shown_with_manage_nicknames_when_member_has_cosmetics`.
8. **The member menu's block and reset ask for confirmation.** Done, revert on request: both
   open a confirm dialog and toast the result (whole-branch review); before, they ran on the
   click. Tests in `crates/flaxative-ui/tests/cosmetics_moderation.rs`.
9. **The name font quotas are per machine, not per instance** (hostile-server review, nit 7):
   moot since 2026-11-27. Charles asked that the client load every font the server offers,
   so there is no per-run quota left to share: no cap on how many name fonts load nor on their
   bytes, for any number of accounts (`every_font_of_two_instances_loads`); the only bound is
   the per-instance safety ceiling of 512 (`NAME_FONTS_PER_INSTANCE_CEILING`), which one
   instance cannot spend for another. What stays shared is the family rule: a family once
   loaded is the machine's, so a hostile instance that claims an honest instance's family
   name first still keeps that one font out for the run (drawn in Fluxer Sans).
10. **The name fonts' crash sentinel is per cache directory**, and after two unclean exits with
   a font (or any font of its media origin) in use it refuses that font (or all of that
   origin's) for 4 clean runs, then 8, 16, ... after each further crash, and says so once in a
   toast. Should it instead turn off every server font for the next run?

## Open issues

- `follow-up` (Decision 14, filed by this task): #1493 a Flaxative "Instance" section (Q1);
  #1494 "Allow banners from other communities" (Q7); #1495 the OpenType Sanitizer on uploads
  (spec §6.1); #1496 "default for new communities" (Q5); #1497 the media-host allow-list on
  every image load (Decision 6).
- `follow-up` from the tasks: #1474 a name font can pass validation yet panic swash on a
  glyph outside the sample (addressed by the whole-branch review: every glyph at every client
  scale, each name checked, the crash sentinel; close it on merge); #1480 a failed reset or block from the member menu is never
  shown; #1484 the last-resort glyph fallback; #1470 `FontMetrics` and the payload family
  check (Task 29 carried the metrics in `FontBytes` and matches the family in the font
  registry; the issue is still open).
- Questions: #1466 refuse unassigned (Cn) code points in font family names?; #1486 the
  parity owner number (decided: 21).
- No `question` issue blocks this sub-project.
