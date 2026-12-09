# Preset banners acceptance

A member picks one of twenty built-in name banners (gradients, patterns, plain tones) in the name
style picker, and every Flaxative build with this work draws it behind the member's name from a
recipe it ships: no picture file, nothing downloaded, a quiet motion on hover. The server stores
and sends only a code, next to `flag` (spec
`docs/superpowers/specs/2026-12-08-flaxative-preset-banners-design.md`, plan
`docs/superpowers/plans/2026-12-08-flaxative-preset-banners.md`; Charles, 2026-12-08: "can we add
more 'generic' name banners?"). The feature list and strings are in
`docs/parity/member-cosmetics.md` ("Preset banners"). Written by preset banners Task 12.

**Result: not accepted yet.** Both halves are built and tested without the live instance.

- **Server:** fork `charles/fluxer` branch `feat-preset-banners` (rebased on the synced fork and
  its Gleam gateway as `presets-rebased`), **merged into `main` at `d60bd6863` and deployed on
  the real instance on 2026-12-09.** Its deploy notes are `.forgejo/DEPLOY-preset-banners.md`
  (pin `api` with its worker and `gateway`; no database step: one new field on member rows,
  `guild_members.preset_banner`, and one on the standing choice, `user_cosmetics_defaults.preset`;
  the off switch is the limit `feature_preset_banners`). No agent has contacted the instance:
  everything below was run against `fluxer-devserver`.
- **Client:** branch `feat-preset-banners` of `charles/fluxer-native` (Tasks 5 to 12), from
  `settings`. Until a live READY lists `preset_banners`, Flaxative is today's client.

## What the automated suite covers

Everything runs against checked-in fixtures and `fluxer-devserver`; no test contacts
`fluxer.forked.io`.

- **The wire** (`fluxer-proto`, Task 6, `tests/preset_banners.rs`): the fork's
  `packages/constants/fixtures/preset_banners/`, vendored byte for byte under
  `fixtures/cosmetics/presets/` (`SOURCE`, `fixtures_match_source`); `PresetCode`'s shape
  (`a_code_has_the_wire_shape`), lenient reading (`hostile_presets_read_as_none`), the request
  shapes byte for byte, a member without a preset written as before
  (`a_member_without_a_preset_is_serialised_as_before`), every server code parses, `Debug`
  never prints the code.
- **The devserver** (Task 7, `crates/fluxer-devserver/tests/preset_banners.rs`): scenarios
  `cosmetics_presets` and `cosmetics_presets_off`, and since Task 12 `cosmetics_presets_accounts`
  (a second login, and `cosmetics_flags` beside it on `localhost`): the advertising, wear,
  clear and keep, an unlisted code refused, the one-of rule row by row
  (`one_of_flag_and_preset`), the GET, the reset, "everywhere" and the standing choice, the
  feature off for one user.
- **The store** (`flaxative-core`, Task 8, `tests/preset_banners.rs`): only a live READY grants
  the capability (`discovery_alone_does_not_grant_it`, `a_live_ready_grants_it`, kept across a
  disconnect, cleared at logout and on an instance change, per account); row precedence
  (`a_row_draws_a_preset_only_while_shown`, `a_row_with_both_draws_the_flag`); the draft's one
  first choice (`picking_one_first_choice_drops_the_others`); the gate
  (`no_preset_is_sent_without_the_capability`); Remove and everywhere carry it; a refusal
  offers "Save without it"; the moderator reset is unchanged.
- **The art** (`flaxative-ui`, Task 5, `tests/preset_art.rs`): every recipe renders the same
  bytes twice, at three sizes, with no NaN; the catalogue's rules (muted, the interest on the
  right, nothing reads as a flag, gradients do not band).
- **Drawing** (Task 9, `tests/preset_banners.rs`): the catalogue is the server's list
  (`the_catalogue_is_the_servers_list`); the raster cache and its bounds; an unknown code and
  a raster not painted yet draw the picture banner; rows without the capability are unchanged;
  a still preset layer equals a picture layer; the name keeps 4.5:1 over the twenty in Dark and
  Light on the drawn pixels (`every_preset_keeps_the_name_at_4_5_to_1`).
- **The picker** (Task 10, `tests/cosmetics_picker_presets.rs`): the section only with the
  capability, in both hosts; twenty tiles in three groups; a pick previews and sends nothing;
  Save, "Remove built-in banner", the flag and "Wear it here" rules; the buttons wait while
  not live; the "not shown" line; the refusal and "Save without it"; the strings.
- **Motion** (Task 11): it follows the banner gates (`motion_follows_the_banner_gates`), starts
  from the still (`ramp_zero_is_the_still`, on the GPU too), the sheen stays under its cap, the
  shader validates with naga; the software renderer, a broken pipeline and
  `FLUXER_NO_FLAG_WAVE=1` draw the still; the clock runs only while something moves; flags'
  wave is untouched.
- **Goldens** (lavapipe): `preset_catalogue`, `member_list_presets`,
  `cosmetics_picker_presets`, `settings_name_style_presets`, each in Dark and Light. No existing
  golden changed.
- **End to end** (`apps/flaxative/tests/preset_banners_acceptance.rs`, Task 12): the whole
  client in-process, reading the row models and the picker (nothing is drawn):
  - `the_rows_carry_their_presets_after_start`: ada `ocean`, grace `gold`, Linus `carbon`, Bob
    `starfield`, mallory `zz_future`; Zoé's flag and relay's picture as before; hedy's `ember`
    not sent (the feature off for her).
  - `pick_save_and_see_it`: a pick previews and sends nothing; Save sends
    `{"preset": "ocean"}`; the user's row carries it; a second account sees it.
  - `picking_a_preset_takes_the_flag_off` (Save sends `flag: null` beside the preset) and
    `picking_a_flag_takes_the_preset_off`.
  - `everywhere_and_remove`: "Use in all communities" carries it to every community; "Remove"
    in one takes it off there (`preset: null`) and leaves the others.
  - `a_moderator_reset_takes_it_off`: "Reset banner and font" is offered on a member who wears
    only a preset, keeps its text, and takes the preset off.
  - `an_unknown_code_shows_the_picture`.
  - `a_restart_shows_the_same`.
  - `upstream_server_gets_no_preset` (Review Focus 1): on `cosmetics_flags` the whole walk
    (the sheet, a pick, Save, "Use in all communities", "Remove", the reset, and a stale
    view's preset writes) sends no body with `preset`; no row carries one; no section.
  - `two_accounts_one_with_presets`.
  - `the_log_names_no_code`.

## Charles's checklist (the server half is deployed)

With Flaxative built from `settings` after the merge (or `feat-preset-banners`), a second
account in a community you share, and a released build (before this work) beside it. Each item
names the test that covers it offline, or "Charles only".

0. **The capability.** `curl -s https://fluxer.forked.io/.well-known/fluxer` shows
   `"preset_banners": true` under `features`; after signing in, item 1's section shows, which
   only a live READY listing `preset_banners` allows. Charles only.
1. **The section.** In "Edit community profile" of a community (its menu, or your own member
   menu) and in Settings → Profile's "Name style" card: "Built-in banners", between "Flag" and
   "Name banner", with the line "Drawn by Flaxative. People on other apps see the banner below
   instead." and twenty tiles in three lines of groups (gradients, patterns, tones). Covered:
   `the_section_shows_only_with_the_capability`, `twenty_tiles_in_three_groups`. Charles only:
   the look of the tiles in the window's theme.
2. **Pick and preview.** Click "Ocean": both sample rows (Dark and Light) show it at once;
   nothing is sent before "Save". Covered: `picking_a_tile_previews_it_and_sends_nothing`,
   `pick_save_and_see_it`.
3. **Save and see it elsewhere.** "Save": your row shows Ocean. The second account (on this
   build) sees it on your row. The released build and the web app show your picture banner, or
   none: exactly what they showed before. Covered: `pick_save_and_see_it` (the second account);
   Charles only: the released build and the web app.
4. **The name stays readable** on every preset, in Dark and Light. Covered:
   `every_preset_keeps_the_name_at_4_5_to_1`. Charles only: the look on his monitors, and
   banding in the gradients (Borealis, Sunset, Dusk, Pearl) on each of them.
5. **Motion.** Hover your row and rest past the banner dwell: Ocean flows; Sunset and Gold
   sheen; Starfield twinkles; Blueprint, Halftone, Awning, Crimson, Cobalt and Emerald never
   move. It stops when the pointer leaves, and stays still with "Reduce motion" on, the window
   in the background, the software renderer, or `FLUXER_NO_FLAG_WAVE=1`. Covered:
   `motion_follows_the_banner_gates`, `the_software_renderer_draws_the_still`,
   `a_broken_pipeline_draws_the_still`, `the_wave_switch_keeps_presets_still`. Charles only: the
   motion itself (Twinkle is the least certain of the three; if it reads badly it becomes a
   sheen in `catalogue.rs`).
6. **One first choice.** Wear a flag, then pick a preset: the flag goes from the draft, and
   Save takes it off. Pick a flag: the preset goes. Turn "Wear it here" on (your own banner):
   the preset goes; pick a preset: "Wear it here" turns off. Covered:
   `picking_a_preset_takes_the_flag_off`, `picking_a_flag_takes_the_preset_off`,
   `picking_one_first_choice_drops_the_others`,
   `picking_a_preset_turns_wear_it_here_off_and_clears_the_flag_row`,
   `wearing_the_own_banner_clears_the_preset`.
7. **Everywhere, Remove, reset.** "Use in all communities" with a preset: every community shows
   it, and a community joined later wears it. "Remove" in one community takes it off there. As
   an owner, a member's menu "Reset banner and font" takes their preset off (the row keeps that
   text). Covered: `everywhere_and_remove`, `a_moderator_reset_takes_it_off`,
   `everywhere_and_the_standing_choice_keep_one` (devserver).
8. **The off switch** (deploy notes): `feature_preset_banners` to 0 for everyone, then a
   gateway restart: the section and the banners go (rows show the picture banner); back to 1:
   every stored choice returns. Covered offline: `a_ready_without_the_entry_takes_it_back`,
   `off_for_the_user_refuses_and_hides`, `the_not_displayed_line`. Charles only: on the real
   instance.
9. **A server without the feature.** An account on upstream (or on a server before the deploy)
   shows no section, sends no `preset` and draws today's rows. Covered:
   `upstream_server_gets_no_preset`, `two_accounts_one_with_presets`,
   `no_preset_is_sent_without_the_capability`, `rows_without_the_capability_are_unchanged`.
10. **A code without a recipe** draws the member's picture banner, never an error. Covered:
    `an_unknown_code_shows_the_picture`, `an_unknown_code_is_unknown_and_draws_the_banner`.
    Charles only: nothing to do unless the server's list grows before the client's.

Charles only, besides the items above:

- **The look of the twenty** on his screens in both themes (the contact sheet
  `preset_catalogue` is the offline view of it).
- **A released build beside the new one** in the same community, before and after a save.
- **The real gateway's READY after the deploy** lists `preset_banners` (item 0).

## Follow-ups (plan Decision 12; to be opened as issues)

- **A community switch for built-in banners** (spec D5): a `nameplate_flags` bit
  `HIDE_PRESETS` (32), its mask, "Show built-in banners" in community Moderation and a display
  walk as flags have; one server task and one client task.
- **A per-user trait and an admin "clear" for built-in banners** (D6):
  `no_preset_banners` and the clear field `preset_banner`, with its enforcement message in 43
  locales, as flags have.
- **User-chosen colours** (D12): a "custom" preset carrying two colours and a pattern id on the
  wire, built on the recipe format.
- **A Light variant per recipe** (D11): lighter stops for the Light theme, doubling the art to
  review.
- **Per-frame procedural motion** (D10): each moving preset as its own shader, instead of
  moving the still's texture.
- **Built-in banners in the fork's web app** (spec §1): it draws no member cosmetics today.
