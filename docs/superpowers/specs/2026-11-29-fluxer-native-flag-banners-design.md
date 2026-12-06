# Flag banners — design (client half)

Date: 2026-11-29. Tracking issue #1528. It builds on member cosmetics (spec
`2026-11-25-fluxer-native-member-cosmetics-design.md`) and personal name banners (spec
`2026-11-28-fluxer-native-personal-name-banners-design.md`, "the personal spec" below). The server
half is the fork's branch `feat-flag-banners` (vendored at `f0ed6b031`, not merged when vendored).

Decisions are marked as in the personal spec: **[Charles]** binding, **[orchestrator]** chosen by the
orchestrating session, **[our call]** chosen here; Charles may overrule the last two.

## 0. Decided

Charles, 2026-11-29:

> "Would it be possible to make it dynamic based on the selected country instead of having to
> generate one per country? ... if all the clients generate the flags the same way, everybody will
> see it right? When the server sets the banner to a country, then the clients generate them? bonus
> points if they're not generated webp/gif and they're rendered realtime"

> "Since I am from Quebec, I would like to add Quebec, at least, as a flag. Also Maryland's flag
> (where I am now) since it's so awesome."

The reference look is Discord's flag nameplates (not their art): the flag fills the right part of
the member row behind the name, fading out to the left, and ripples as in a wind.

So a flag banner is **not a picture file**. The server stores and sends a code; every client
draws the flag from art it already has, and animates the wind live. **[Charles]**

## 1. The wire (the fork's contract)

- `cosmetics.flag` on a member: an upper-case code as stored, present only when worn, shown by the
  community and allowed. 253 codes (`FlagBannerCodeType`): the 249 ISO 3166-1 alpha-2 codes, `EU`,
  `UN`, and the subdivisions `CA-QC` and `US-MD`. A member wearing only a flag arrives as
  `cosmetics: {nameplate: null, name_font: null, flag: "CA-QC"}`. The `nameplate` key is unchanged
  (the member's banner, or its fallback).
- Wearing: `flag` on `PUT /guilds/{g}/members/@me/cosmetics` and `PUT /users/@me/cosmetics/everywhere`
  (string sets, `null` clears, absent keeps). `INVALID_FORM_BODY` on `flag`; `MISSING_PERMISSIONS`
  when the feature is off for the user (clearing always allowed).
- `GET /guilds/{g}/members/@me/cosmetics` gains `flag` and `flag_displayed`.
- Moderator reset: `flag: true`; an empty body clears the flag too; `nameplate: true` alone does not.
- Guild `nameplate_flags` bit 2 (4) hides flags in the community. The guild PATCH carries
  `nameplate_flags_mask` (1, 4 or 5) beside `nameplate_flags`; the server applies
  `(stored & !mask) | (flags & mask)`; without a mask only bit 0 is applied (what released builds
  send). Changing bit 0 and/or 2 costs one of the 4 flips per 10 minutes.
- Capability: discovery `features.flag_banners`, READY `flag_banners`.

## 2. Client rules

- **Capability.** `Session::flag_banners` is the last **live** READY's answer, under the personal
  spec's rule (§5.7 amended): never from discovery or a cached READY, kept across a disconnect,
  false after logout. Sending is gated on `flag_banners_live()` (that answer and the gateway live
  on that READY's connection). Without it: no flag UI, no `flag` sent, no flag drawn even when a
  payload carries one: exactly today's client. **[orchestrator]**
- **Gates.** `gate_flags` after `gate_personal` (`App::run`): `SetCosmetics.flag`,
  `ResetCosmetics.flag` and bit 2 of a guild PATCH (with its mask) are stripped when not live; a
  request left empty is answered as failed. The picker does not rely on it: a flag part waits
  (buttons off, draft kept) while not live, so no save is silently partial.
- **Precedence.** A row draws the member's flag when it has one, the capability is shown, and
  "Show member name styles" is on; else exactly today's banner. A code without art (or whose art
  failed) draws the banner: never an error. While the art loads, no layer. **[our call]**
- **Moderation.** "Name banners" gains "Show flag banners" (bit 2, inverted). On a server with flag
  banners the PATCH sends the changed switches as the mask and only their bits; on a server without
  them, byte for byte the legacy body (bit 0 alone, no mask).
- **Moderator reset.** While live it sends `flag: true` with the banner and font; the menu row then
  reads "Reset banner, font and flag" for a member wearing a flag. **[our call]**

## 3. Drawing (`widgets::flag_banner`)

### 3.1 Restyle (Charles, 2026-11-29, after trying the first build)

> "The flags aren't stylized very well and they kinda look like shit. I'd prefer if they were
> like... angled (z axis) and not that bright?"

> "Also ours fades to completely black on the left which I do not like."

He attached Discord's France, Mexico and Norway flag nameplates as the look (their treatment, not
their art). The orchestrator measured them, and a real nameplate file Charles supplied: one tint
colour fills the picture and only its alpha ramps, 0, 5, 13, 28, 57, 102, 162, 222, 255, 255, 255
(of 255) at 0, 10, …, 100 % of the width; the art sits in the right ~35 %. **[Charles]** for the
look; the numbers below are **[our call]**, calibrated on those references.

The banner (`compose.rs`) is now the whole row, composed once per size and theme:

- **Tint.** One colour per flag: the commonest colour of its hoist (the art's left eighth); when
  that is white, black or grey (saturation < 0.3 or value < 0.18), the flag's most saturated colour
  covering at least 3 % of it. Dark: scaled so its largest channel is at most 0.50; Light: mixed
  55 % towards the row's background. Laid over the whole row with the nameplate alpha curve above
  (a faint cast by 20 %, about 22 % at half the width, full from 80 %), over the row's own
  background, so its hover and selection still show at the left and it never fades to black.
- **Flag.** In the right 32 % of the row behind a slanted edge with a soft ramp (5 % of the width),
  the art leaned by its structure, read from the art on the 256 px probe: how uniform its columns
  and its rows are (the share of each line its commonest colour holds, averaged; detailed
  emblems inside a band only dent it). Columns more uniform by over 0.22: bands across (France,
  Mexico, Italy, Canada) shear 0.75 (about 37°); rows more uniform by over 0.22: bands along
  (Germany, the United States, Spain, India) shear 0.30 and turn 0.30 rad; else crosses and
  emblems (Norway, Sweden, Switzerland, Japan, Korea, Brazil, Britain, Australia, Quebec,
  Maryland) shear 0.18. The lean's direction alternates with a stable
  hash of the code (FNV-1a). Scaled just enough that the leaned art covers its part with no gap
  (a search over the scale, the emblem's focus kept as near as the coverage allows), drawn over
  the art's own average colour so seams between its shapes never let the tint through.
- **Muting** by content: the flag part's mean luma brought down to at most 0.21 (Light 0.55).
  Dark: highlights above 0.32 compressed to 22 % (white becomes about 0.47 luma: a large white
  field such as Japan's, Korea's or Cyprus's is a soft grey, never a glare; tested: no pixel of
  the part above 0.58 with the satin), 15 % of saturation taken off. Light, with body (after
  Charles found the first Light version washed out): 30 % of saturation taken off, only colours
  lighter than 0.80 luma eased towards the background, then 12 % towards it overall, so the
  flag reads as a coloured band over the pale tint.
- **Satin:** a lighter band (+10 %) along the slant at 55 % across the part, and up to 14 %
  darkening at its lower left; factors only.
- **Scrim:** the banners' scrim behind the text, at 60 % of its alpha in the dark themes (the flag
  is muted and the tint faint where text is), whole in Light. The name keeps 4.5:1 (tested on the
  drawn pixels for JP, CA, US, DE, FR, NO, MX, CA-QC, US-MD in Dark and Light).
- **Wave (GPU, on hover):** only the flag part moves, along the art's leaned stripes, at most
  4.5 % of the height, with a sheen travelling across the part once per 4 s loop; the tint never
  moves; at ramp 0 the still exactly. The uniform grew from 16 to **32 bytes** (the banner's edge,
  slant, ramp width and stripe direction).
- The picker's country list keeps the plain flag art; the sample rows show the banner.

### 3.2 Pipeline

- **Art** (`art::art_for`; Charles, 2026-11-29, of the emoji set's flags: "these flags don't
  look that good, can we another source for them?"): every flag is compiled in, the same on
  every server and independent of its emoji set, and never requested. The 251 codes (249
  ISO 3166-1 alpha-2, `EU`, `UN`) are lipis/flag-icons' 4:3 SVGs (MIT, commit `4612960f`),
  losslessly minified and gzip-compressed (`assets/flags/set/<CODE>.svgz`, 555 KB in all; resvg
  decompresses one only when it is first drawn); Quebec and Maryland are the Wikimedia Commons
  files (public domain). Provenance, licence and the comparison with a second renderer:
  `assets/flags/README.md`. A code without art (a later server's addition) draws the banner.
  Nepal's pennant (transparent around it) is drawn whole on the row's background.
- **Raster** (`raster::rasterise`): resvg, once per (code, size, theme), at 2x the row, never on
  the UI thread (at most 3 jobs on short-lived threads, delivered as `UiMessage::FlagRastered`).
  Hardened: no image hrefs, no fonts, 256 KiB source cap, 16,384-node cap (twice the most
  detailed flag), size caps, `catch_unwind`.
- **Cache** (`raster::Cache`, in `media::State`): the 48 rasters wanted nearest the viewport first,
  plus 48 recently drawn; each at most 464 × 120 × 4 = 223 KB (`MAX_TEXTURE_BYTES`; a plain row is
  464 × 80 = 148 KB), at most 21 MB of pixels in the worst case (about 7 MB for 48 plain rows), held
  by the CPU and in iced's image atlas. Failures remembered by art identity (at most 256 codes).
  Until a row's raster is there, the row draws its banner.
- **Still** (not hovered, before the 200 ms dwell, reduced motion, window not focused unless "stay
  interactive", the software renderer, a failed pipeline, `FLUXER_NO_FLAG_WAVE=1`): the image.
- **Waving:** a wgpu shader through iced's shader widget (`wave.rs`, `flag_banner.wgsl`), one draw
  per waving flag; the texture uploaded once (at most 4 kept); per frame only the 32-byte uniform.
  The pipeline and textures are made under wgpu error scopes; an error marks the wave broken (the
  still from then on). The animation clock runs only while a wave is actually drawn on the GPU.
  (iced's own emoji SVG rendering parses Twemoji with resvg's default options, image hrefs
  resolved: a separate question, not changed here; flags no longer go through it.)

## 4. Picker

Both hosts ("Edit community profile", Settings → Profile → "Name style") gain a **"Flag"** section
between the "Your banner" card (or the sample rows) and the banner tiles: the chosen flag (art and
name) with "Change…" and "Remove flag", or "Choose a flag…". The list ("countries and regions") is
searchable by name, other name and code, accents and case ignored, alphabetical by name (Quebec and
Maryland among the countries), each row the flag's art, the name and the code; it is virtualised
(only the rows near its 240 px view are built, and their art asked for). Names: tzdata's
`iso3166.tab` (public domain) plus aliases written here (`assets/flags/README.md`).

- The member wears one of a flag, their own banner, or neither: picking a flag turns "Wear it here"
  off (a Save then clears the personal slot), and turning it on drops the flag. The banner tiles keep
  their "shown here when the first choice isn't" meaning. **[orchestrator]**
- "Save" sends the draft's `flag`; "Remove flag" then Save sends `null`; "Use in all communities"
  sends the flag shown; "Remove" takes the flag off too.
- Where the community hides flags (bit 2, or `flag_displayed: false`): "{Community} doesn't show
  flag banners. Members here see the banner below instead." as real text, and the samples preview
  the banner (what members see).
- The samples preview the flag, waving while banners may animate (no hover, as a banner's preview).

## 5. Deviations from the contract and open points

- `GET …/members/@me/cosmetics` is fetched only with personal banners live (it is that feature's
  route on the client); on a server with flags and without personal banners the picker reads the
  flag from the member object, which omits a hidden flag.
- The devserver serves no flag art (the client bundles it all); the banner fallback for a code
  without art is tested with an unassigned code (`ZZ`).

## 6. Tests and goldens

Proto: `tests/flag_banners.rs` (vendored fixtures and their hashes, parse and round trip, request
shapes, the three PATCH bodies byte for byte, every server code parses). Core:
`tests/flag_banners.rs` (capability, row precedence, stripping, reset, the switch with its mask, the
legacy PATCH). UI: `tests/flag_banners.rs` (row layer, fallback, motion gates, contrast, software
still, GPU wind, the raster bound), `tests/cosmetics_picker_flags.rs`, the switch in
`tests/guild_settings_name_banners.rs`; unit tests of the art resolver, the rasteriser, the wave and
the shader (naga). Devserver: `tests/flag_banners.rs`. Goldens: `member_list_flags`,
`cosmetics_picker_flags_list`, `cosmetics_picker_flags_preview`, `cosmetics_picker_flags_hidden`,
`guild_settings_moderation_flag_banners`, each in Dark and Light.
