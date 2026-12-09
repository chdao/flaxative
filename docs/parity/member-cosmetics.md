# Member cosmetics parity

Banners behind member-list rows and name fonts (sub-project 21 "Member cosmetics"; spec
`docs/superpowers/specs/2026-11-25-fluxer-native-member-cosmetics-design.md`, plan
`docs/superpowers/plans/2026-11-25-fluxer-native-member-cosmetics.md`; supersedes #1414): the
deliberate deviations, the feature list, every new user-visible string with its spec section
and file, and the open follow-ups. Written by Member cosmetics 35 (#1450). The owner's checks
are `docs/acceptance/member-cosmetics.md`.

**There is no original.** Member cosmetics are a feature of Charles's server fork
(`charles/fluxer`, branch `feature/member-cosmetics`) and of Flaxative only. The original web
client copies known member fields and dispatches events through a registry, so it ignores the
member object's `cosmetics` key and `GUILD_NAMEPLATES_UPDATE` and shows nothing (spec §3.1,
§8); upstream servers and fork builds without the feature advertise nothing, and Flaxative then
shows nothing and sends nothing (the capability rule). Everything below is therefore a
Flaxative-only addition; nothing of the original changed, and against `origin/settings` the
only golden that changed is `settings_accessibility.png` (Decision 9).

Statuses are as in `overlay.md`: `done` (with "Partial:" when something is missing), `later
(N)` or `not planned` with a reason; a deviation is `done` and says "deviation:"; `later (21)`
is a follow-up of this sub-project, not yet scheduled, named by its issue. This file is
not read by `cargo xtask parity-check` (like `multi-instance.md`); its one setting is in
`settings.toml` (`accessibility-show-member-name-styles`, owner 21, `done`; the plan said 15,
which is voice messages, #1486). Screenshots are the golden images of `crates/flaxative-ui/tests/screenshots.rs`
(`fixtures/golden/`), each in Dark and Light (`light_<name>`). Native paths: `core/` =
`crates/flaxative-core/src/`, `ui/` = `crates/flaxative-ui/src/`, `platform/` =
`crates/flaxative-platform/src/`, `app/` = `apps/flaxative/src/`.

## Deviations

| Area | Item | Status | Native client |
| --- | --- | --- | --- |
| Everywhere (1) | "Set everywhere" answers `202 {guild_count}` (spec §5.4) and gives the skipped count (§5.6) | done | deviation (plan Decision 7): the server answers `202 {guild_count, skipped_count}` after the cheap checks, then a worker writes. The picker shows "Applied in N communities." and, when some block the banner, "1 community blocks this banner and was skipped." / "N communities block this banner and were skipped." `ui/screens/main/cosmetics_picker.rs` `everywhere_text` (Task 30) |
| Capability (2) | Spec §5.7: cosmetics UI hidden without the capability; fields drawn if they appear | done | deviation (plan Decision 8, the capability rule): the cosmetics sheet behind "Edit community profile" (the row itself shows on every server since Community profiles 7, #1092, and leads to Settings → Profile without the capability), the Profile "Name style" card, the Banners tab, "Banners from other communities" and the two member-menu rows appear only while the account's server advertises `member_cosmetics`; without it no cosmetics request is sent and a row carries no cosmetics even if a payload had some (they cannot appear there), so no banner or font is downloaded. `core/selectors/cosmetics.rs`, `core/cosmetics/`. Tests `no_cosmetics_request_without_capability`, `upstream_server_gets_zero_cosmetics_requests` |
| Accessibility (3) | Spec §5.9 "Show member name styles" | done | deviation (plan Decision 9): always shown, under Accessibility → Visual, a machine-local setting `[accessibility] show_member_name_styles = true`, so the existing `settings_accessibility` golden is the one that changed. `ui/screens/settings/accessibility.rs` (Task 33); `settings.toml` `accessibility-show-member-name-styles`. Screenshot `settings_accessibility` |
| Flaxative-only (4) | The web client shows no cosmetics | done | deviation (spec §2 non-goals, §8): Flaxative draws banners and name fonts; the web client and older Flaxative builds show plain rows. Nothing is planned for the web client |
| Scrim (5) | Spec §5.9: scrim at 55 % in Dark | done | deviation (for Charles to decide): 65 % (`SCRIM_ALPHA_DARK`), because 55 % fails the spec's own WCAG 4.5:1 test over a white banner; Light 70 % as specified. `ui/widgets/nameplate.rs` (Task 26). Test `member_list_banners.rs` contrast cases |
| Scrim edge (7) | The scrim behind a three-line row (#1413) | done | deviation (whole-branch review; revert on request): the scrim ends in a horizontal gradient after the longest line, not a hard edge: 80 px, eased (deviation 11). `ui/widgets/nameplate.rs`. Screenshots `member_list_banner`, `member_list_banner_activity` |
| Rounded box (9) | Spec §5.9: the banner fills the row | done | deviation (asked by Charles 2026-11-27, "on discord the box has rounded corners"): the banner, its dimming and its scrim are a box with rounded corners of `--radius-md` (6 px, the channel rows' highlight radius; the member row has no highlight of its own), so the row's corners show the list's surface; a row cut by the scroll viewport is cut square there. The corners are cut by a ring in the colour around the row drawn last, over the square picture and dimming (one anti-aliased curve on both of iced's renderers; rounding each of them instead lets the picture show through as a faint outline); the picker's samples are cut in the sheet's colour, so they are rounded tiles. `ui/widgets/nameplate.rs` `corner_radius`, `corner_ring`, `layer_on`; `cosmetics_picker.rs` `sample_backdrop`. Tests `member_list_banners.rs` `banner_box_has_rounded_corners`, `member_list_banner_row_has_rounded_corners`. Screenshots `member_list_banner*`, `cosmetics_picker_*` and the other scenes with banner rows |
| Dimmed, not hidden (11) | Spec §5.9: the banner fades in from 30 % to 70 % of the row, nothing of it left of 30 % | done | deviation (asked by Charles 2026-11-27, "on discord the name style banners don't go completely dark on the left side"; spec §5.9's fade to nothing is superseded): as on Discord, the banner shows across the whole row and is dimmed towards the left by one eased gradient in the list's colour, `DIM_ALPHA_DARK` 0.72 / `DIM_ALPHA_LIGHT` 0.78 at the left edge, none from `FADE_END` (70 %) on, so the row's left end shows the banner's colour darkened (lightened in Light): pure red as about `#5a1116` in Dark, `#efb8ba` in Light. Under the text the dimming is the larger of the gradient and the scrim. One dimming for every row, as on Discord (Charles 2026-11-27, "do as Discord does": a scrim made stronger per row for its custom status or game clock drew a boxy, nearly opaque patch): the scrim is 0.65 / 0.70 (Dark / Light) under every row's text, whatever lines it has, and eases to nothing over 80 px past the text (smoothstep) so that its end shows no edge. The name keeps 4.5:1 over a white and a black banner (4.68:1 / 5.10:1); the secondary lines are not held to it and are measured at (worst banner, Dark / Light): custom status 2.91:1 / 1.99:1, the game's line the same since game icons §7.8 (2026-11-29; the #1413 game name had 4.95:1 / 6.25:1 and the green clock 1.93:1 / 1.17:1, which moved to the Activity cards, off the banner); offline rows 1.25 to 2.46:1. The tests record these so that they cannot get worse. `ui/widgets/nameplate.rs` `dim_alpha`, `gradient_alpha`, `scrim_alpha`, `scrim_at`, `dimming_at`. Tests `member_list_banners.rs` `left_edge_of_a_saturated_banner_shows_its_colour`, `dimming_falls_from_the_left_edge_to_nothing_at_fade_end`, `every_pixel_lies_between_the_banner_and_the_surface`, `contrast_of_text_chat_over_white_and_black_banners_is_at_least_4_5`, `secondary_lines_keep_their_measured_contrast`, `text_keeps_its_contrast_at_its_start_middle_and_end`, `scrim_ends_in_an_eased_gradient`. Screenshots `member_list_banner*`, `cosmetics_picker_*` and the other scenes with banner rows |
| Confirms (8) | Spec §6.3: "Block this banner here", "Reset banner and font" | done | deviation (whole-branch review; revert on request): both ask in a confirm dialog first, naming the banner (when a list names it) or the member, and toast the result. `ui/screens/main/menus/cosmetics.rs`. Screenshot `member_menu_cosmetics` |
| Lists (6) | A community holds at most `max_guild_nameplates` banners (20 by default) | done | deviation (for Charles to decide): the client keeps a community's list to 200 (`GUILD_LIST_MAX`, the fork's `MAX_INSTANCE_NAMEPLATES`; an admin may raise a community's limit) and the instance catalogue to 200 banners (`CATALOGUE_NAMEPLATES_MAX`, Member cosmetics 35); its fonts to the safety ceiling `NAME_FONTS_PER_INSTANCE_CEILING` (512), see Name fonts (10). `core/cosmetics/mod.rs` |
| Name fonts (10) | Spec §5.10: at most 12 name fonts and 8 MiB per run | done | deviation (asked by Charles 2026-11-27, "the client shouldn't have a limit on the fonts, it should load all the fonts available on the server"): no client cap on name fonts, neither on how many nor on their bytes, for any number of accounts; every font of every instance's catalogue that passes validation is loaded (each file at most 1 MiB, validated as before), also once the server's `MAX_INSTANCE_FONTS` (24 today) is raised. One safety ceiling per instance remains, `NAME_FONTS_PER_INSTANCE_CEILING` = 512 (`core/cosmetics/mod.rs`): the catalogue keeps at most its first 512 fonts (a cut catalogue is logged once per account at warn, with the instance's host only) and the image cache tries at most 512 distinct font URLs per media origin per run (`platform/images.rs`, `FONT_TOO_MANY_FONTS`). It is not a product limit: no real instance comes near it; it only stops a hostile or broken instance from having the client download, validate and register fonts without end (each costs a download, a validation and up to 1 MiB of memory, and each registered family name is interned for the life of the process, since iced cannot unload a font). Loads are paced, not capped: at most `FONT_LOADS_IN_FLIGHT` (4, twice the validation gate's two) on their way at a time, the picker's shown font and the rows in view first, then the member list's rows near its viewport, then the rest of the picker's list in the background (`ui/screens/main/media.rs` `fonts_to_request`). Tests `every_font_of_a_long_catalogue_loads_and_each_row_is_in_its_own_font`, `a_long_font_list_loads_the_rows_in_view_first`, `every_font_of_two_instances_loads`, `every_visible_row_ends_up_in_its_font`, `a_hostile_catalogue_is_cut_at_the_ceiling`, `every_font_file_of_an_origin_up_to_the_ceiling` |

## Feature list

| Area | Item | Status | Native client |
| --- | --- | --- | --- |
| Capability | `features.member_cosmetics` in discovery, `member_cosmetics` in READY's `gateway_features`; per account; no probe (§5.7) | done | `core/session.rs` `Session::member_cosmetics`, `App::cosmetics_supported`, `ApiRequest::is_cosmetics` (Task 19) |
| Member key | `cosmetics: {nameplate, name_font}`, lenient (a bad value is "none"), no source community (§5.5) | done | `crates/fluxer-proto/src/models/cosmetics.rs` (Task 16) |
| Store | Catalogue at READY, when the picker opens and for an unknown font (once a minute); community lists when the picker opens (rail order, 4 in flight); `GUILD_NAMEPLATES_UPDATE` (§5.5, Decisions 10, 11) | done | `core/cosmetics/` (Task 20) |
| Banner | Fills the row from the right, cover from 5:1, dimmed towards the left to 70 % (deviation 11), scrim, offline opacity, three-line rows, streamer mode (§5.9, Q11) | done | `ui/widgets/nameplate.rs`, `ui/screens/main/member_list.rs` (Task 26). Screenshots `member_list_banner`, `member_list_banner_offline`, `member_list_banner_activity`, `member_list_banner_long_name` |
| Hover | Animates only while its row is hovered, from the first frame; never with reduced motion, unfocused or by `gif_auto_play`; one at a time (§5.9) | done | `ui/screens/main/media.rs` (Tasks 24, 27). Screenshot `member_list_banner_hover` |
| Images | Rows near the viewport only; at most 40 still banners decoded; media hosts only, capped while streaming (§6.4, §7, Decisions 5, 6) | done | `ui/images.rs` `request_restricted`, `platform/images.rs` `get_restricted` (Tasks 24, 25). Whole-branch review: a banner is WebP, at most 640x128 by its header before decoding, a still its first frame within 1 MiB, an animation at most 150 frames of at least 20 ms; restricted loads keyed apart from ordinary ones, redirects within the origin; a failure that cannot succeed is not retried (`platform/tests/banner_bounds.rs`, `decode_peak_alloc.rs`, `restricted_loads.rs`). Re-check: every WebP (banners and the ordinary path) is walked before decoding, and a bitstream whose own size is not its frame's or the canvas's, a frame outside the canvas or a chunk past the file is refused (`platform/src/webp_shape.rs`, `tests/webp_shapes.rs`). Second re-check: the decoder itself is patched (`third_party/image-webp`: bitstream size checked before allocating, chunks within the RIFF, frames where the walk finds them, libwebp's group cap, a budget of 16 bytes per canvas pixel and 4 MiB per decode); only the walked bytes are decoded, "Copy image" included; four decodes at a time (`decode_peak_alloc.rs`, `decode_fuzz_alloc.rs`). Third re-check: every ordinary picture has a kind whose canvas its header must fit (avatars 1024, banners 2400, emoji 512, boxed attachments 2048, unsized 4096, originals 16384), image-webp gets its memory limit and a separate 1 B/px budget for codes, decodes reserve their cost from a 512 MiB pool; honest q100 lossy-alpha animations decode again; the font sentinel decrements on a clean end and records fonts before validating them (`webp_decode_bounds.rs`, `font_sentinel.rs`) |
| Name font | The name in the member's font, 16 px on a 20 px line, fallback to Fluxer Sans; validated (tables, family, `fsType`, sample, "W" advance, x-height), every font of every catalogue with no per-run cap (the spec said 12 and 8 MiB: see Name fonts (10)), by content hash; member list only (§5.3, §5.9, §5.10, Q6) | done | A loaded name font is left out of cosmic-text's last-resort glyph fallback, so it draws no other text's missing glyph (#1484: the vendored cosmic-text's patch b, `exclude_from_last_resort_fallback`; `a_name_font_draws_no_glyph_of_another_text`). `platform/cosmetic_fonts.rs` (Task 28), `ui/cosmetic_fonts.rs`, `member_list.rs` (Task 29). Whole-branch review (#1474): every glyph rasterised at 16 px times 1, 1.25, 1.5 and 2 within the 2 s budget; each name shaped and rasterised in its font off the UI thread, at the exact size the window draws it (16 px times the zoom times the monitor's factor, at every subpixel offset; drawn in the font only once it passed at the zoom times every monitor factor reported this run, the default font before the factor is known), shaped both the ways iced may draw it (cosmic-text `Basic` for ASCII, `Advanced` otherwise), before it is drawn in it (`ImageLoader::check_font_text`, `LoadedFonts::font_for_name`; a failed name keeps Fluxer Sans); at most 512 font files per media origin (the safety ceiling, Name fonts (10)), two validations at a time, an origin's fonts stopped after three of them over budget twice (re-check: per origin, name checks never strike); a crash sentinel in the cache directory counts unclean ends per font hash and per media origin and refuses a font (or every font of its origin) after two, for 4 clean runs then twice as long after each further crash (second re-check), said once in a toast; SIGINT, SIGTERM, SIGHUP and the Windows session end count as clean (`app/main.rs`, `runtime::quit_signal`, `platform/session_end.rs`). Screenshots `member_list_name_font`, `member_list_name_font_fallback`, `member_list_name_font_refused` |
| Picker | "Edit community profile" in the community menu: "Name banner" (None, Instance, one section per community with banners), "Name font", live sample rows in both themes, an animated banner playing on them without a hover while the picker shows (asked by Charles 2026-11-27: "in the Name Style section, the preview should be animated no?"; not under reduced motion or unfocused; the one banner animation then, over a hovered member list row; the tiles stay stills), "Save", "Remove", "Use in all communities" (§5.8) | done | `ui/screens/main/modals/community_profile.rs`, `cosmetics_picker.rs` (Task 30). Above its sections the sheet has the row "Nickname, avatar, banner, bio, pronouns and accent color" with "Edit in Profile settings", which closes it and opens Settings → Profile on that community (Community profiles 12, #1092; off while the "Your banner" card's upload is out). Screenshots `community_profile_sheet`, `community_profile_sheet_link`, `cosmetics_picker_banners`, `cosmetics_picker_fonts` |
| Profile | Settings → Profile "Name style" card with "Use in all my communities" (§5.8) | done | `ui/screens/settings/profile.rs` (Task 30). Screenshot `settings_profile_name_style` |
| Banners tab | Community settings → Banners: grid with name, creator, worn-by count, upload with 5:1 crop preview, rename, delete, count against the limit (§5.8, Q8, Q10) | done | `ui/screens/entity_settings/guild/banners.rs` (Task 31). Screenshots `guild_settings_banners`, `guild_settings_banner_upload_crop` |
| Moderation | "Banners from other communities" (`MANAGE_GUILD`), "Block this banner here", "Reset banner and font" (`MANAGE_NICKNAMES`, only on members ranked below) (§5.8, §6.3, Q7) | done | `ui/screens/entity_settings/guild/moderation.rs`, `core/menus/user.rs` (Task 32), `ui/screens/main/menus/cosmetics.rs` (the confirms and toasts, whole-branch review; a failed reset or block is now toasted with the reason, #1480). The blocked list names and pictures each banner, "Unknown banner" for one the client does not know (and, since the re-check, on the picker's tiles and the Banners tab for a banner whose name is blank; server error messages capped at 200 and filtered). Re-check: a blocklist fetch answered after a later save's answer is dropped (`core/cosmetics/actions.rs`). Screenshots `guild_settings_moderation_blocked_banners`, `member_menu_cosmetics` |
| Toggle | "Show member name styles" (§5.9, Q12) | done | Row 3 of the deviations |
| Instance admin | A Flaxative "Instance" section (§5.8, Q1) | later (21) | #1493; the instance admin uses the server's admin panel ("Cosmetics" page) |
| Allow switch | "Allow banners from other communities" (§6.3 option 4, Q7) | later (21) | #1494; needs a server change |
| Font sanitiser | OTS on uploads (§6.1) | later (21) | #1495; server |
| New communities | "Default for new communities" (Q5) | later (21) | #1496; needs a server change |
| Allow-list | The media-host allow-list on every image load (Decision 6) | done | #1497: `ImageCache::get` (every ordinary load) refuses a URL off the accounts' media hosts (their media and static CDN endpoints) before anything is asked, as `get_restricted` does; every picture the client shows is on them (avatars, icons, emoji, stickers, badges, attachments, and remote pictures through the media proxy's `/external/` route). `platform/tests/images.rs` (`ordinary_loads_come_from_the_media_hosts_only`), `app/tests/token_origins.rs` (`token_origin_image_loader`) |

## Strings

Every new user-visible string. The spec's, word for word (Global Constraints, "Strings"):

| String | Spec | File |
| --- | --- | --- |
| "Edit community profile" | §5.8 | `core/menus/guild.rs` `EDIT_COMMUNITY_PROFILE` |
| "Name banner", "Name font" | §5.8 | `ui/screens/main/cosmetics_picker.rs` `NAME_BANNER`, `NAME_FONT` |
| "Name style" | §5.8 | `ui/screens/settings/profile.rs` `NAME_STYLE` |
| "Use in all my communities" | §5.8 | `ui/screens/settings/profile.rs` `USE_IN_ALL_MY_COMMUNITIES` |
| "Use in all communities" | §5.8 | `cosmetics_picker.rs` `USE_IN_ALL_COMMUNITIES` |
| "None", "Instance", "Default" | §5.8 | `cosmetics_picker.rs`, `core/selectors/cosmetics.rs` |
| "Save", "Remove" | §5.8 | `cosmetics_picker.rs` `SAVE`, `REMOVE`; the Banners tab's "Save" (rename) and the blocklist's "Remove" too |
| "Banners" | §5.8 | `ui/screens/entity_settings/guild/banners.rs` `TITLE`, the settings sidebar |
| "Banners from other communities" | §5.8, §6.3 | `ui/screens/entity_settings/guild/moderation.rs` `BLOCKED_BANNERS` |
| "Block this banner here" | §5.8, §6.3 | `core/menus/user.rs` `BLOCK_NAMEPLATE_HERE` |
| "Reset banner and font" | §5.8, §6.3 | `core/menus/user.rs` `RESET_MEMBER_COSMETICS` |
| "Show member name styles" | §5.9 | `ui/screens/settings/accessibility.rs` `SHOW_MEMBER_NAME_STYLES` |

Written by the tasks (no spec wording; collected here as the Global Constraints ask):

| String | Where | File |
| --- | --- | --- |
| "Unavailable" | a font the client refused, in the font picker (§5.8) | `cosmetics_picker.rs` `UNAVAILABLE` |
| "You are not in any community yet.", "Not applied: 1 community blocks this banner.", "Not applied: {n} communities block this banner." | "Use in all …" applied nowhere (whole-branch review) | `cosmetics_picker.rs` `NO_COMMUNITIES`, `everywhere_text` |
| "Block this banner in this community? Everyone wearing it here loses it, and unblocking it later does not give it back.", "Block banner" | the block confirm (whole-branch review) | `ui/screens/main/menus/cosmetics.rs` `BLOCK_CONFIRM_BODY`, `BLOCK_CONFIRM_BUTTON` |
| "Take this member's banner and name font off in this community? They can choose them again.", "Reset" | the reset confirm | `menus/cosmetics.rs` `RESET_CONFIRM_BODY`, `RESET_CONFIRM_BUTTON` |
| "Banner blocked in this community.", "Banner and font reset.", "Could not block the banner: {reason}", "Could not reset the banner and font: {reason}" | the toasts after a block or reset | `menus/cosmetics.rs` |
| "Unknown banner" | a blocked banner the client does not know | `moderation.rs` `UNKNOWN_BANNER` |
| "Banners behind names and custom name fonts in the member list." | the description of "Show member name styles" | `ui/screens/settings/accessibility.rs` `SHOW_MEMBER_NAME_STYLES_DESCRIPTION` |
| "Saved." | the picker after a save | `cosmetics_picker.rs` `SAVED` |
| "Applied in {n} community/communities.", "1 community blocks this banner and was skipped.", "{n} communities block this banner and were skipped." | "Use in all …" (Decision 7) | `cosmetics_picker.rs` `everywhere_text` |
| "This community blocks this banner." | a save refused with `NAMEPLATE_BLOCKED_IN_GUILD` (§5.8) | `cosmetics_picker.rs` `BLOCKED_SAVE` |
| "That banner or font is no longer available." | a save refused with `UNKNOWN_NAMEPLATE` / `UNKNOWN_COSMETIC_FONT` | `cosmetics_picker.rs` `UNKNOWN_SAVE` |
| "You're doing that too often. Try again {in a few seconds / in N seconds / in N minutes / in N hours}." | a write rate-limited (429) with the server's wait: the picker (sheet and Settings → Profile "Name style"), the Banners tab, the moderation section and its block/reset toasts. Counted from the refusal, rounded up: under 5 s "in a few seconds", 5–90 s seconds, up to 90 minutes minutes, beyond hours | `cosmetics_picker.rs` `rate_limited_text`, `try_again_in` |
| "You can try again now." | a 429 whose wait is over by the time it is drawn | `cosmetics_picker.rs` `RATE_LIMIT_OVER` |
| "You're doing that too often. Try again in a moment." | a 429 that named no wait | `cosmetics_picker.rs` `RATE_LIMITED_SAVE` |
| the server's message ("You don't have the permissions required to perform this action.") | a save or "Use in all …" refused with 403 `MISSING_PERMISSIONS` (an instance limit of 0) | `cosmetics_picker.rs` `status` |
| "Members can wear this community's banners behind their name in the member list, here and in the other communities they are in. Banners are cut to 5:1 from the middle." | the Banners tab's description | `banners.rs` `DESCRIPTION` |
| "This community has no banners yet." | the empty Banners tab | `banners.rs` `NO_BANNERS` |
| "Upload banner", "Banner name", "Name your banner", "Upload", "Uploading…", "Cancel" | the upload form | `banners.rs` |
| "Cut to 5:1 from the middle, as members will see it.", "Reading the picture…", "This picture has no preview. It can still be uploaded." | the crop preview (Q10) | `banners.rs` `CROP_NOTE`, `READING`, `NO_PREVIEW` |
| "Uploaded by {name}", "Worn by {count}", "Animated", "Rename", "Delete" | a banner tile | `banners.rs` |
| "Delete this banner? Everyone wearing it loses it." | the delete confirmation | `banners.rs` `DELETE_CONFIRM` |
| "This community blocks that banner.", "That banner is no longer available.", "You're doing that too often. Try again in …" | Banners tab errors (the last is the picker's `rate_limited_text`, `RATE_LIMITED_SAVE` without a wait) | `banners.rs` `BLOCKED_ERROR`, `UNKNOWN_ERROR`, `RATE_LIMITED_ERROR` |
| "This community's banners could not be loaded.", "Try again" | the Banners tab's list failed | `banners.rs` `LOAD_ERROR`, `TRY_AGAIN` |
| "The name must be between 2 and 32 characters." | a banner name refused before sending | `core/cosmetics/actions.rs` `NAMEPLATE_NAME_LENGTH` |
| "Banner file is too large. Choose a file smaller than {size}." | an upload over the limit, before sending | `core/cosmetics/actions.rs` `refuse_image` |
| "That image is invalid. Try another one." | an upload of a type the server refuses (existing string, `INVALID_IMAGE_MESSAGE`) | `core/chat/dms.rs` |
| "Members can't wear these banners here, and anyone wearing one here loses it. To block a banner, right-click a member who wears it and choose \"Block this banner here\"." | "Banners from other communities" | `moderation.rs` `BLOCKED_BANNERS_DESCRIPTION` |
| "No banners are blocked." | the empty blocklist | `moderation.rs` `NO_BLOCKED_BANNERS` |
| "This community blocks that banner.", "That banner or font is no longer available.", "You're doing that too often. Try again in …" | moderation errors and toasts (the picker's `UNKNOWN_SAVE`, `rate_limited_text`, `RATE_LIMITED_SAVE` without a wait) | `moderation.rs` `BLOCKED_ERROR`, `UNKNOWN_ERROR`, `RATE_LIMITED_ERROR` |

## Follow-ups

- #1493 a Flaxative "Instance" section (Q1); #1494 "Allow banners from other communities" (Q7);
  #1495 the OpenType Sanitizer (spec §6.1); #1496 "default for new communities" (Q5); #1497
  the allow-list on every image load (Decision 6): filed by Member cosmetics 35 (Decision 14).
- #1484 (follow-up of Task 29); #1474 and #1480 (Tasks 28, 32) are addressed by the
  whole-branch review, to close on merge; #1470 (Task 29's interface), #1466 and
  #1486 (questions); the per-origin share of the name font quotas (hostile-server review,
  nit 7) is moot since there are no quotas (2026-11-27; `docs/acceptance/member-cosmetics.md`,
  item 9).

## Personal name banners

A member-list banner of the user's own, one by default, worn in one community or all of them,
and a community switch that decides whether members' own banners are shown there (personal name
banners: spec `docs/superpowers/specs/2026-11-28-fluxer-native-personal-name-banners-design.md`,
plans `docs/superpowers/plans/2026-11-28-personal-name-banners-{server,client}.md`, #1516;
Charles 2026-11-28, D1–D3 "Go"). Written by personal name banners client Task 10; the owner's
checks are `docs/acceptance/personal-name-banners.md`. Shown and sent only while the account's
server listed `personal_nameplates` in this connection's READY (`Session::personal_nameplates_live`);
everything else draws and sends exactly as before, so no existing golden changed and the new
scenes are `PERSONAL_BANNER_SCREENS` of `crates/flaxative-ui/tests/screenshot_suite.rs`.

### Deviations

| Area | Item | Status | Native client |
| --- | --- | --- | --- |
| Flaxative-only (P1) | The web client has no UI for personal banners | done | deviation (spec §2 non-goals): the web client shows no member cosmetics at all (deviation 4), so no card, no upload and no switch; the fork's API serves them to any client, and nothing is planned for the web client |
| No crop (P2) | Spec §8.1: the picture is cut to 5:1 from the middle | done | deviation: no pan or zoom; the preview says "Preview of your banner, cut to 5:1 from the middle" (the Banners tab's flow, `ui/screens/main/banner_upload.rs`, plan Decision 6). Pan and zoom: #1518 |
| Flags (P3) | Plan Decision 2: the switch's PATCH carried the community's flags with bit 0 changed | done | deviation (the fork's code wins, amended 2026-11-28): the PATCH carries bit 0 only (`{"nameplate_flags": 0 or 1}`), as the fork refuses any other bit and keeps the stored ones; the client keeps every bit it reads (READY, `GUILD_UPDATE`, the store). `core/admin/guild.rs`. Tests `switch_sends_bit_0_only_and_keeps_the_rest`, `hiding_community_shows_the_fallback_to_others_and_explains_it_to_the_wearer` |
| Everywhere count (P4) | `EverywhereAccepted.hidden_count` written only when above 0 | done | changed by Task 10: always written, as the fork's `CosmeticsEverywhereResponse` requires it (an answer the client never sends; `crates/fluxer-proto/src/models/cosmetics.rs`) |

### Feature list

| Area | Item | Status | Native client |
| --- | --- | --- | --- |
| Capability | `features.personal_nameplates` (reported only), `personal_nameplates` in READY's `gateway_features`; sent only under `personal_nameplates_live()` (spec §5.7, §8.5) | done | `core/session.rs`, `core/effect.rs` `needs_personal_nameplates`, `strip_personal_fields`, `gate_personal` (Task 3). Tests `no_personal_request_without_capability`, `no_personal_field_before_this_connections_ready`, `upstream_and_old_fork_get_zero_personal_requests` |
| Wire | `nameplate.personal`, `nameplate_flags` (every bit kept), the slot routes, `personal_nameplate_id`, `personal_nameplate`, `hidden_count`, `MAX_PERSONAL_NAMEPLATES`, 503 with `Retry-After` (§5) | done | `crates/fluxer-proto/src/models/cosmetics.rs` (Task 1), `crates/fluxer-api/src/cosmetics.rs` (Task 2); vendored OpenAPI and fixtures of the fork's unmerged branch head (Task 10, #1520) |
| Card | "Your banner" in both picker hosts: count, upload with the 5:1 preview, "Replace…" and "Delete" with their confirms, "Wear it here" (a draft sent with Save) or "Use in all my communities", the hidden and blocked explanations as text after the switch, limit 0 with a banner (delete only), buttons off while offline, the still on the card and its animation on hover only (§8.1, §8.6); its buttons and switch reached with Tab and Shift+Tab (the focus ring; Enter or Space does what a click does; a button that is off is passed over; none takes a key while a layer is over the card, #1567) | done | `ui/screens/main/personal_banner.rs` (`FOCUS_*`, `ui/widgets/key_press.rs`; tests `keyboard_reaches_the_cards_buttons`, `keyboard_reaches_the_confirms_buttons`), `cosmetics_picker.rs`, `modals/community_profile.rs`, `ui/screens/settings/profile.rs` (Task 8); `core/selectors/cosmetics.rs` `personal_card`, `personal_preview` (Task 4). Screenshots `cosmetics_picker_personal_empty`, `cosmetics_picker_personal`, `cosmetics_picker_personal_hidden`, `cosmetics_picker_personal_upload_crop`, `settings_profile_name_style_personal` |
| Fallback | The tiles titled "Name banner — shown here when your own banner isn't" while the user wears theirs here; the sample rows follow the server's rule (§5.3, §8.1, D2) | done | `core/selectors/cosmetics.rs` `NAME_BANNER_FALLBACK`, `tiles_are_fallback` (Tasks 4, 8) |
| Switch | Community settings → Moderation → "Name banners": "Show members' own banners" (`MANAGE_GUILD`), saved with "Save changes" (§8.3, D1) | done | `ui/screens/entity_settings/guild/moderation.rs`, `core/admin/guild.rs` `FieldEdit::ShowPersonalBanners` (Task 9). Screenshot `guild_settings_moderation_name_banners` |
| Menu | "Block this member's banner here" and its confirm for a personal banner; "Reset banner and font" unchanged (§6.3, §8.4) | done | `core/menus/user.rs`, `ui/screens/main/menus/cosmetics.rs` (Task 9). Screenshot `member_menu_cosmetics_personal` |
| Row | A personal banner is drawn exactly as a community one (§8.4) | done | no drawing change; test `personal_row_layout_equals_community_row_layout`. Screenshot `member_list_personal_banner` |
| Forgetting | A replaced or removed personal picture leaves memory and disk (§8.4, Decision 5) | done | `core` `Effect::ForgetMedia`, `platform/images.rs` `ImageCache::forget`, `ui/images.rs` `Images::sync_forgotten` (Tasks 4, 6). Tests `forget_removes_memory_and_disk_files`, `replaced_banner_reloads_from_the_new_url` |
| Report | A report category for a banner (§6.3) | not planned | spec §6.3 keeps the existing user report; ask Charles: #1519 |
| Other communities | "Allow banners from other communities" as bit 1 (D3) | later (21) | #1494; bit 1 is reserved and kept by the client |

### Strings

The spec's, word for word (§8; client plan Global Constraints, "Strings"):

| String | Spec | File |
| --- | --- | --- |
| "Your banner", "Your banner, animated" | §8.1, §8.6 | `ui/screens/main/personal_banner.rs` `YOUR_BANNER`, `YOUR_BANNER_ANIMATED` |
| "Upload banner…", "Replace…", "Delete", "Wear it here", "Use in all my communities" | §8.1 | `personal_banner.rs` `UPLOAD_BANNER`, `REPLACE`, `DELETE`, `WEAR_IT_HERE`, `USE_IN_ALL_MY_COMMUNITIES` |
| "Your new banner replaces this one in every community where you wear it." | §8.1 | `personal_banner.rs` `REPLACE_CONFIRM` |
| "Delete your banner? It comes off in every community where you wear it.", "People who already loaded it may still have a copy." | §8.1 | `personal_banner.rs` `DELETE_CONFIRM`, `DELETE_FINE_PRINT` |
| "{Community} doesn't show members' own banners. Members here see the banner below instead." | §8.1 | `personal_banner.rs` `hidden_text` |
| "Name banner — shown here when your own banner isn't" | §8.1 | `core/selectors/cosmetics.rs` `NAME_BANNER_FALLBACK` |
| "Applied in {n} communities. {m} don't show members' own banners; your banner below shows there." | §8.1 | `ui/screens/main/cosmetics_picker.rs` `everywhere_text_with_hidden` ("1 doesn't" for one) |
| "Applied in {n} communities. {m} don't show banners from other communities." | #1541 | `ui/screens/main/cosmetics_picker.rs` `everywhere_text_hidden_by` with `HiddenKind::OtherCommunity` (a community's banner sent everywhere; "1 doesn't" for one) |
| "Your instance doesn't allow personal banners on your account right now. It isn't shown anywhere." | §8.1 | `personal_banner.rs` `LIMIT_ZERO` |
| "This community blocks your banner." | §8.1 | `personal_banner.rs` `BLOCKED` |
| "Your old banner is still being removed. Try again in a moment." | §8.1 | `core/cosmetics/personal.rs` `PERSONAL_BUSY` |
| "Name banners", "Show members' own banners", "Members can upload a banner of their own and wear it in every community that shows them. Turn this off to show only instance and community banners here. Choices are kept." | §8.3 | `ui/screens/entity_settings/guild/moderation.rs` `NAME_BANNERS`, `SHOW_PERSONAL_BANNERS`, `SHOW_PERSONAL_BANNERS_DESCRIPTION` |
| "Block this member's banner here", "Their own banner is blocked here, and so is any picture they upload in its place." | §8.4 | `core/menus/user.rs` `BLOCK_PERSONAL_NAMEPLATE_HERE`, `ui/screens/main/menus/cosmetics.rs` `BLOCK_PERSONAL_CONFIRM_BODY` |
| "Preview of your banner, cut to 5:1 from the middle" | §8.6 | `ui/screens/main/banner_upload.rs` `PERSONAL_PREVIEW` |

Written by the tasks (no spec wording):

| String | Where | File |
| --- | --- | --- |
| "You've reached the maximum number of personal name banners." | an upload refused with `MAX_PERSONAL_NAMEPLATES` | `core/cosmetics/personal.rs` `PERSONAL_MAX` |
| "Replace", "Replacing…" | the replace form's button | `personal_banner.rs` `REPLACE_BUTTON`, `REPLACING` |
| "Your banner could not be loaded.", "Loading…" | the card's list failed or on its way ("Try again" is the Banners tab's) | `personal_banner.rs` `LOAD_FAILED`, `LOADING` |
| "You can change this once you're connected again." | the switch while the connection is not live | `moderation.rs` `NAME_BANNERS_NOT_LIVE` |

### Follow-ups

- #1494 (bit 1, D3; noted 2026-11-28), #1518 (pan and zoom), #1519 (a report item, ask
  Charles), #1520 (re-vendor after fork PR 29 merges; done): filed by client Task 10.

## Flag banners

Members wear a country's or region's flag behind their member-list row, drawn by the client from
art it has and waving live while hovered (#1528; spec
`docs/superpowers/specs/2026-11-29-fluxer-native-flag-banners-design.md`; acceptance
`docs/acceptance/flag-banners.md`). The web app has no flag banners: nothing to match there.

### Feature list

| Feature | Where | Status |
| --- | --- | --- |
| A member's flag over their banner in the member list (right 48 %, faded, under the scrim) | `ui/widgets/flag_banner/`, `member_list::row_flag` | done |
| The banner as fallback for a code without art | `member_list::row_flag` (`Lookup::NoArt`) | done |
| Still with a fold shading; waving on the GPU while hovered after the dwell | `flag_banner::wave`, `member_list::row_motion` | done |
| Quebec and Maryland bundled (public domain, Wikimedia Commons) | `ui/assets/flags/` | done |
| "Flag" in the picker, the searchable country and region list | `ui/screens/main/flag_picker.rs` | done |
| One of a flag, the own banner, or neither | `cosmetics_picker::update`, `personal_banner::update` | done |
| "Show flag banners" in community Moderation (bit 2, `nameplate_flags_mask`) | `moderation.rs`, `core/admin/guild.rs` | done |
| The moderator reset takes the flag off | `core/cosmetics/actions.rs`, `core/menus/user.rs` | done |

### Strings

| String | File |
| --- | --- |
| "Flag", "Choose a flag…", "Change…", "Remove flag", "Done", "Search countries and regions", "No country or region matches.", "Your flag shows where communities show flag banners." | `ui/screens/main/flag_picker.rs` |
| "{Community} doesn't show flag banners. Members here see the banner below instead." | `flag_picker.rs` `hidden_line` |
| "Show flag banners", "Members can wear the flag of a country or region behind their name. Turn this off to show their banner instead here. Choices are kept." | `moderation.rs` `SHOW_FLAG_BANNERS`, `SHOW_FLAG_BANNERS_DESCRIPTION` |
| "Reset banner, font and flag" | `core/menus/user.rs` `RESET_MEMBER_COSMETICS_FLAG` |
| "Flag banners are not available on this connection right now." | `core/effect.rs` `FLAGS_NOT_AVAILABLE` |

### Deviations

- Country names are tzdata's usual English names ("Britain (UK)", "Korea (South)"), searched by
  common other names too.
- `GET …/members/@me/cosmetics` is read only with personal banners live (see the spec §5).

## Preset banners

Members wear one of twenty built-in name banners (gradients, patterns, plain tones) behind their
member-list row, drawn by the client from a recipe it ships, moving quietly while hovered; the
server stores and sends only a code next to `flag` (spec
`docs/superpowers/specs/2026-12-08-flaxative-preset-banners-design.md`; acceptance
`docs/acceptance/preset-banners.md`). **Flaxative and fork addition, not in upstream**: needs
`preset_banners` in READY's `gateway_features` (Charles's fork, merged into `main` at `d60bd6863`
and deployed 2026-12-09); without it nothing shows and nothing is sent. The web app has no
preset banners: nothing to match there. No setting of its own ("Show member name styles" covers
them), so no entry in `settings.toml`.

### Feature list

| Feature | Where | Status |
| --- | --- | --- |
| Twenty recipes in three groups, painted on the CPU, the same bytes on every machine | `ui/widgets/preset_banner/{catalogue,paint}.rs` | done (`preset_catalogue`) |
| A member's preset behind their row, as the picture of the banner layer (its dimming and scrim) | `ui/widgets/preset_banner/{raster,mod}.rs`, `member_list::row_preset` | done (`member_list_presets`) |
| Row precedence: the flag, else the preset, else the picture banner | `core/selectors/cosmetics.rs` `RowCosmetics::first_choice` | done |
| The picture banner as fallback for a code without a recipe or a raster not painted yet | `member_list::row_preset` (`Lookup::Unknown`, `Lookup::Pending`) | done |
| Motion on hover after the dwell (sheen, flow, twinkle; six never move), still under reduced motion, unfocused, the software renderer or `FLUXER_NO_FLAG_WAVE` | `ui/widgets/preset_banner/motion.rs`, `member_list::row_preset_motion` | done |
| "Built-in banners" in "Edit community profile" and Settings → Profile's "Name style" card | `ui/screens/main/preset_picker.rs` | done (`cosmetics_picker_presets`, `settings_name_style_presets`) |
| One of a flag, a preset, the own banner, or none; `flag: null` beside a preset | `cosmetics_picker::update`, `core/cosmetics/` | done |
| "Use in all communities", "Remove", and the moderator reset take it along or off | `cosmetics_picker.rs`, `core/menus/user.rs` | done |
| The capability from the last live READY; the gate strips `preset` without it | `core/session.rs`, `core/effect.rs` `gate_presets` | done |
| A community switch, a per-user trait, an admin clear | — | not planned (spec D5, D6; follow-ups) |

### Strings

| String | File |
| --- | --- |
| "Built-in banners", "Remove built-in banner", "Drawn by Flaxative. People on other apps see the banner below instead." | `ui/screens/main/preset_picker.rs` `BUILT_IN_BANNERS`, `REMOVE_BUILT_IN_BANNER`, `EXPLANATION` |
| "Built-in banners aren't shown right now. Members see the banner below instead." | `preset_picker.rs` `NOT_DISPLAYED` |
| "Built-in banners aren't available to you here.", "Save without it" | `preset_picker.rs` `PRESET_REFUSED`, `SAVE_WITHOUT_IT` |
| The twenty names ("Borealis" … "Pearl"; `topo` is "Contours") | `ui/widgets/preset_banner/catalogue.rs` |
| "Built-in banners are not available on this connection right now." | `core/effect.rs` `PRESETS_NOT_AVAILABLE` |

### Deviations

- Picking one of the "Name banner" tiles takes a worn preset off, as it does a flag (the flags'
  rule of 2026-11-30); the spec only said the tiles keep their meaning as the fallback.
- English names only (spec D16), as the flag list's country names.

## Community tags

A community sets a short tag (one to four letters or digits) with a small badge, and a member
wears one community's tag after their name everywhere (#1530; spec
`docs/superpowers/specs/2026-11-30-fluxer-native-guild-tags-design.md`; acceptance
`docs/acceptance/guild-tags.md`). The web app has no community tags: nothing to match there; the
reference look is Discord's server tags (Charles's screenshots on the issue), not their art.

### Feature list

| Feature | Where | Status |
| --- | --- | --- |
| The chip (badge and text, 16 or 18 px, theme colours) after a name | `ui/widgets/tag_chip.rs` | done (`guild_tags_channel`) |
| In the cozy and compact message headers | `ui/widgets/message_row.rs` | done (`guild_tags_channel`, `guild_tags_compact`) |
| In the member list rows, the user panel, the voice rows | `member_list.rs`, `user_area.rs`, `voice_participants.rs` | done (`guild_tags_channel`) |
| In the DM list, the friends page, the profile popout | `dms/mod.rs`, `friends/list.rs`, `profile_popout.rs` | done (layout tests in `tests/guild_tags.rs`) |
| The name cut first, then the chip dropped; row heights unchanged | `tag_chip::fit`, `message_row.rs` | done (`tests/guild_tags.rs`) |
| Hostile texts bounded (formatting, length, stacked marks, width) | `core/guild_tags.rs` `bounded_text`, `tag_chip::text_cap` | done |
| The tag card: icon, name, chip, "Go to community" or "Join", its states | `ui/screens/main/tag_card.rs` | done (`guild_tags_card`) |
| Community settings → Tag: text with the server's rule, badge picker, invite, preview, Save, Remove | `ui/screens/entity_settings/guild/tag.rs` | done (`guild_settings_tag`) |
| "Show other communities' tags" in community Moderation (bit 3, `nameplate_flags_mask`) | `moderation.rs`, `core/admin/guild.rs` | done (`guild_tags_hidden` shows the bit's effect) |
| Settings → My Profile → "Community tag", the choice read from `GET /users/@me/guild-tag` | `ui/screens/settings/profile.rs`, `core/guild_tags.rs` `wear_model` | done (`settings_profile_community_tag`) |
| Accessibility → "Show community tags" (this machine), only with the capability | `ui/screens/settings/accessibility.rs` | done (`tests/guild_tags.rs`; `settings_accessibility` has no capability and no switch) |
| `GUILD_TAG_UPDATE`, the merge rule of a worn tag, the capability and its gate | `core/users.rs`, `core/session.rs`, `core/effect.rs` `gate_tags` | done (`core/tests/guild_tags.rs`) |
| "Community tag" in the settings search | `ui/screens/settings/search.rs` | not planned: the section exists only with the capability, which the search's rows do not see ("Show community tags" is found, with the capability) |

### Strings

| String | File |
| --- | --- |
| "Tag", "Members can wear this community's tag after their name, in every community and in direct messages.", "Tag text", "CUBE", "1 to 4 letters or digits.", "Badge", "No badge", "Search emoji", "This community", "Emoji", "Invite", "No invite", "The tag card shows \"Join\" with this invite.", "Create an invite that never expires (Invites) to offer \"Join\" on the tag card.", "Loading invites…", "Preview", "Save", "Remove tag", "You can change this once you're connected again." | `entity_settings/guild/tag.rs` |
| "Enter 1 to 4 letters or digits.", "A tag has at most 4 characters.", "No invisible or formatting characters.", "Too many accents on one letter.", "No keycaps, circled letters or struck-through letters.", "Only letters and digits (no spaces, punctuation or emoji)." | `tag.rs` (the text rule's refusals) |
| "You need Manage Community to change its tag.", "That emoji isn't one of this community's any more. Pick another badge.", "That badge isn't a single emoji. Pick another one.", "The server refused this tag. Check the text, and pick an invite that never expires and has no use limit.", "This community is not available.", "You're doing that too often. Try again in {n} seconds." | `core/guild_tags.rs` (save refusals) |
| "You're not a member of that community any more.", "That community has no tag any more.", "You can't wear a community tag on this instance." | `core/guild_tags.rs` (wear refusals) |
| "Go to community", "Join", "This community no longer has a tag.", "Couldn't load this tag. Try again in a moment.", "Loading…" | `ui/screens/main/tag_card.rs` |
| "Community tag", "Wear the tag of one of your communities after your name, everywhere.", "None", "None of your communities has a tag yet." | `ui/screens/settings/profile.rs` |
| "Show other communities' tags", "Members can wear the tag of another community after their name. Turn this off to show only this community's tag here. Choices are kept." | `moderation.rs` `SHOW_OTHER_TAGS`, `SHOW_OTHER_TAGS_DESCRIPTION` |
| "Show community tags", "The small community tag after members' names, everywhere they are shown." | `accessibility.rs` |
| "Community tags are not available on this connection right now." | `core/effect.rs` `TAGS_NOT_AVAILABLE` |

### Deviations

- The client's check of a tag's text is a hint: it has no Unicode normalisation or segmentation
  tables, so it counts NFKC's composition of Latin, Greek and Cyrillic letters itself and leaves
  unassigned code points to the server (spec §2). It agrees with every row of the fork's table.
- The Profile selector shows the answer of `GET /users/@me/guild-tag`, not the own user's `tag`,
  which READY and `USER_UPDATE` send as `null` while the profile is hidden or restricted.
