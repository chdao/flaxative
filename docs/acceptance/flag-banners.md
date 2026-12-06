# Flag banners acceptance

A member wears a flag (a country, `EU`, `UN`, Quebec or Maryland) behind their member-list row;
the server stores only the code, and every client draws the flag from its own art and waves it
live while the row is hovered (#1528; spec
`docs/superpowers/specs/2026-11-29-fluxer-native-flag-banners-design.md`; Charles, 2026-11-29:
"make it dynamic based on the selected country … bonus points if they're not generated webp/gif
and they're rendered realtime", and "I would like to add Quebec … Also Maryland's flag"). The
feature list and strings are in `docs/parity/member-cosmetics.md` ("Flag banners").

**Result: not accepted yet.** Both halves are built and tested without the live instance.

- **Server:** fork `charles/fluxer` main `27016e2bf` (branch `feat-flag-banners`, head
  `f0ed6b031`, server PR 33), **merged and deployed 2026-11-29**; discovery reports
  `features.flag_banners: true`.
- **Client:** branch `feat-flag-banners` of `charles/fluxer-native`, from `settings`.

## What the automated suite covers

Everything runs against `fluxer-devserver` (`cosmetics_flags`) and checked-in fixtures; no test
contacts `fluxer.forked.io`.

- The wire: the fork's `packages/constants/fixtures/flag_banners/`, vendored byte for byte under
  `fixtures/cosmetics/flags/` (`SOURCE`); the three PATCH bodies match byte for byte; every code
  of the vendored `FlagBannerCodeType` parses (`crates/fluxer-proto/tests/flag_banners.rs`).
- The capability and the gates (`crates/flaxative-core/tests/flag_banners.rs`): only a live READY
  grants it; no `flag` field, flag reset or bit 2 leaves without it; the legacy PATCH on a server
  without flags is unchanged.
- Drawing (`crates/flaxative-ui/tests/flag_banners.rs`, unit tests in `widgets/flag_banner/`): the
  row's layer, the banner fallback, the motion gates (hover and dwell, reduced motion, an
  unfocused window, the software renderer), the GPU wind (two clock values, two pictures; skipped
  without an adapter), the name's 4.5:1 over JP, CA, US and DE in Dark and Light, at most 48
  rasters however long the list, the shader validated by naga without a GPU.
- The picker (`crates/flaxative-ui/tests/cosmetics_picker_flags.rs`) and the switch
  (`guild_settings_name_banners.rs`).
- Goldens: `member_list_flags`, `cosmetics_picker_flags_list`, `cosmetics_picker_flags_preview`,
  `cosmetics_picker_flags_hidden`, `guild_settings_moderation_flag_banners` (Dark and Light).

## Charles's checklist (once the server half is deployed)

1. In "Edit community profile" of a community, open "Flag", search "québec", pick Quebec, Save:
   your row shows Quebec's flag on its right, fading to the left; your name stays readable.
2. Hover your row and rest: the flag ripples, the fly more than the hoist; it stops when the
   pointer leaves, and never moves with "Reduce motion" on or the window in the background.
3. Pick Maryland and "Use in all communities": every community shows it.
4. With "Wear it here" on (your own banner), pick a flag: the switch turns off; turn it on: the
   flag goes.
5. As the owner, Community settings → Moderation → "Show flag banners" off, Save: flags disappear
   from that community's list; the picker there says the community doesn't show flag banners;
   "Show members' own banners" keeps its state.
6. A member's menu "Reset banner, font and flag" takes their flag off.
7. On a client without the feature (or before the deploy), nothing of the above shows.

## Open issues

- The fork branch is unmerged: re-vendor its fixtures and OpenAPI from the fork's main after the
  merge.
