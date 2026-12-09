# Flaxative — Preset name banners design

Date: 2026-12-08. Status: **Design, nothing built.** It builds on member cosmetics (spec
`2026-11-25-fluxer-native-member-cosmetics-design.md`), personal name banners (spec
`2026-11-28-fluxer-native-personal-name-banners-design.md`) and above all flag banners (spec
`2026-11-29-fluxer-native-flag-banners-design.md`, "the flag spec" below), whose shape it copies:
the server stores and sends a code, every client draws the art itself.

Charles, 2026-12-08: "can we add more 'generic' name banners?" He then chose, among the ways to
do it: **built-in preset banners anyone can pick** (gradients, patterns, colours), drawn by the
client like flag banners, with a small server change (a preset field next to `flag`), plus the
art and the picker.

Decisions are marked like this:
- **[Charles]**: Charles decided it, and it is binding.
- **[our call]**: this design chose it. The recommended answer and the alternative are in §14.
  The six that most need his word are repeated as questions in §15.

Paths:
- Client paths are relative to `origin/settings` at `113a00836`.
- `fork:` paths are in Charles's server fork `charles/fluxer`, read in the checkout
  `~/src/fluxer-activities` at `origin/main` = `f8cc1930e` (flag banners, community tags, the
  banner switches and unread counts merged). That checkout is read only.

Evidence: every claim about the server or the client was read in the source at those commits.
Nothing here was run. What could not be checked without building is listed in §13.

---

## 0. Decided

Charles, 2026-12-08 **[Charles]**:

1. **Presets are built into the client.** A preset banner is not a picture file. The server
   stores and sends a short code; every client draws the banner from a recipe it ships.
2. **Anyone can pick one**, where the server has the feature. No upload, no slot, no approval.
3. **The server change is small**: a preset field next to `flag` in member cosmetics, with its
   capability and its off switch.

### Five findings that shape the design (read before §4)

1. **A flag banner's whole server footprint is one nullable text column** on the member row
   (`guild_members.flag_banner`), validated against a list in
   `fork:packages/constants/src/CosmeticsConstants.ts` and written by one function
   (`fork:fluxer_api/src/api/cosmetics/CosmeticsService.ts`, the row builder near line 1406:
   `if (choice.flag !== undefined) next.flag_banner = outcome.flag ?? null;`). A preset is the
   same thing with another list. No table, no index, no blob, no DDL on either backend.
2. **Most of the flag server work was the community switch** (`HIDE_FLAGS`, bit 2 of
   `nameplate_flags`: the PATCH mask, the flip budget, the `flag_display_changed` walk and its
   ledger), the per-user trait and the admin "clear" field with its message in 43 locales.
   Flags need them because a flag is a statement. An abstract gradient is not, so this design
   leaves all three out (§14 D5, D6). That is what keeps the server half small.
3. **A picture banner's row layer already guarantees the name's contrast over any picture.**
   `crates/flaxative-ui/src/widgets/nameplate.rs` dims the picture towards the left and lays a
   scrim behind the row's text, tested at 4.5:1 over a white picture in Dark and a black one in
   Light (`MIN_CONTRAST`, `tests/member_list_banners.rs`). A preset drawn *as the picture of
   that layer* inherits the guarantee whatever its art is. Flags needed their own composition
   (tint, slanted edge, muting); presets do not.
4. **Flags are composed on the CPU once and animated on the GPU from that still**
   (`widgets/flag_banner/{compose,raster,wave}.rs`): the software renderer, the goldens and a
   failed pipeline all draw the still, and "at ramp 0 the still exactly" needs no second
   implementation of the art. Presets keep that split (§6.4).
5. **A released client that sets a flag knows nothing of presets.** If the server kept both,
   new clients could not tell which the member chose last. So the server keeps at most one of
   the two on a member row (§4.3).

## 1. Goal

A member opens the name style picker, sees a grid of about twenty built-in banners (gradients,
patterns, plain tones), clicks one, saves, and everyone on a Flaxative build with this work sees
that banner behind the member's name: sharp at any size, the same on every machine, with a
quiet motion while the row is hovered. Nobody uploads anything and the instance stores no art.

### Non-goals

- **User-chosen colours** (a "make your own gradient"). A follow-up; the recipe format (§5.2)
  is the natural base for it, the wire would need parameters instead of a code (§14 D12).
- **A community switch** to hide presets, and a per-user trait or admin "clear" for them
  (§14 D5, D6).
- **The fork's web app.** It draws no member cosmetics today (`fork:fluxer_app` only names
  them in the audit log); it keeps showing nothing.
- **Presets as community or instance banners** (a community offering "its" presets). Presets
  are the same for everybody.
- **New flags.** Country and region flags stay the flag feature's.
- **Presets anywhere a picture banner is not drawn today.** They appear where name banners do:
  the member list's rows and the picker's samples.

## 2. Acceptance

1. On a server with the feature, both picker hosts show "Built-in banners" with every preset
   of §5.1 as a tile, drawn from the recipe, in the window's theme.
2. Picking one shows it at once on both sample rows (Dark and Light). Nothing is sent before
   "Save".
3. After "Save", a second account on the same build sees the preset on the member's row.
   A released build (before this work) and any other client see the member's picture banner,
   or none: exactly what they saw before.
4. The name on a preset row keeps 4.5:1 in Dark and Light, for every preset.
5. Hovering the row past the banner dwell moves an animated preset (§5.3); reduced motion, an
   unfocused window, the software renderer or `FLUXER_NO_FLAG_WAVE=1` keep it still.
6. Picking a preset drops a worn flag and the own banner's "Wear it here"; picking a flag or
   wearing the own banner drops the preset. A member never shows two.
7. "Use in all communities" carries the preset; "Remove" takes it off; a moderator's "Reset
   banner and font" takes it off too.
8. Turning `feature_preset_banners` off (§4.5) removes the section and the banners; choices
   stay stored and return when it is turned on again.
9. A server without the feature (upstream, or the fork before the deploy) gets no `preset` in
   any request and draws exactly today's client. No existing golden changes.
10. A code the client has no recipe for draws the member's picture banner, never an error.

## 3. What exists

### 3.1 The server (fork, `f8cc1930e`)

- **The member key.** `cosmetics` on a member: `{nameplate, name_font}` plus `flag` when a
  flag is worn, shown and allowed (`fork:fluxer_api/src/api/cosmetics/MemberCosmeticsView.ts`,
  `resolveFlag` and the builder after it). The flag "never changes which banner is reported":
  `nameplate` is what it would be without one, so a client that ignores `flag` draws the
  picture banner.
- **Wearing.** `PUT /guilds/{g}/members/@me/cosmetics` and
  `PUT /users/@me/cosmetics/everywhere` take `MemberCosmeticsUpdateRequest`
  (`fork:packages/schema/src/domains/cosmetics/CosmeticsSchemas.ts`): a string sets, `null`
  clears, an absent key keeps. `WearCheck.ts` refuses a flag with `MISSING_PERMISSIONS` when
  `feature_flag_banners` is off for the user or the user has the trait. Clearing is always
  allowed. Saves share the limits `member_cosmetics_saves_per_minute` (10) and
  `member_cosmetics_everywhere_per_minute` (3).
- **The standing choice.** "Use in all communities" is kept on the server
  (`user_cosmetics_defaults`) and applied to communities joined later
  (`CosmeticsService.ts`, near line 834); it holds the flag too.
- **`GET /guilds/{g}/members/@me/cosmetics`** answers the caller's stored choices, with
  `flag` and `flag_displayed`.
- **Moderator reset.** `DELETE /guilds/{g}/members/{u}/cosmetics` with `nameplate`,
  `name_font`, `personal_nameplate`, `flag` (each `true`); an empty body removes everything.
- **Capability.** Discovery `features.flag_banners` (`InstanceController.ts`, from
  `flagBannersAvailable()`); READY's `gateway_features` lists `flag_banners` only when the
  API's session data names it in `enabled_gateway_features` (`RpcService.ts`,
  `ENABLED_GATEWAY_FEATURES`) and the gateway knows the name
  (`fork:fluxer_gateway/src/session/session_ready_dispatch.erl`, `opt_in_gateway_features/0`),
  less `disabled_gateway_features`.
- **Off switch.** The limit key `feature_flag_banners` (scope user, a toggle, default 1):
  0 in every rule turns the feature off for everyone.
- **The gateway keeps members in memory.** A limit change sends no member update, so held
  members keep their flag until they next change or the gateway restarts
  (`fork:.forgejo/DEPLOY-flag-banners.md` §6). The same will hold for presets.
- **Fixtures for the client** live in `fork:packages/constants/fixtures/flag_banners/` and are
  vendored byte for byte (`fixtures/cosmetics/flags/SOURCE` lists their hashes).

### 3.2 The client

- **Protocol.** `crates/fluxer-proto/src/models/cosmetics.rs`: `FlagCode` (fixed bytes, `Copy`,
  a `Debug` that never names the code), `MemberCosmetics::flag` (lenient, written only when
  set), `SetCosmetics::flag: Patch<FlagCode>`, `ResetCosmetics::flag`.
- **Core.** `Session::flag_banners` is the last **live** READY's answer; `App::flag_banners_shown()`
  and `flag_banners_live()`; `RowCosmetics.flag`; `effect::gate_flags` strips flag parts unless
  live (`crates/flaxative-core/src/effect.rs`, `App::run` calls the gates in the order
  personal, flags, tags, switches).
- **Drawing.** `widgets/flag_banner`: art → raster (off the UI thread, at most 3 jobs, a cache
  of 48 + 48 rasters in `media::State`) → the still as an image, or the wave shader on hover
  (`media::member_banner_animates`' gates). `widgets/nameplate.rs` draws picture banners:
  picture, dimming gradient, scrim, corner ring.
- **Picker.** `screens/main/cosmetics_picker.rs`, in two hosts: "Edit community profile" and
  Settings → Profile's "Name style" card. From the top: two sample rows, the "Your banner"
  card, the "Flag" section (`flag_picker.rs`), then "Name banner" with its tiles ("None",
  "Instance", one section per community) and "Name font". The member wears one of a flag,
  their own banner, or neither; the tiles are the fallback "shown here when the first choice
  isn't". Buttons: "Save", "Remove", "Use in all communities".
- **Member list.** `screens/main/member_list/mod.rs`, `row_flag` and the match after it: a
  ready flag raster is drawn instead of the banner; pending or without art, the banner.

## 4. The wire (fork additions)

Names are final (§14 D1); the plan repeats them.

### 4.1 The code

A preset code is 2 to 16 characters, lower-case: `^[a-z][a-z0-9_]{1,15}$`. Lower case keeps it
apart from flag codes at a glance. The server accepts exactly the codes of
`PRESET_BANNER_CODES` (the twenty of §5.1) **[our call, §14 D2]**; anything else is
`INVALID_FORM_BODY` on `preset`.

### 4.2 Fields

- **Member payloads:** `cosmetics.preset`, present only when the member wears a listed preset,
  member cosmetics and preset banners are both on for that member, else left out. A member
  wearing only a preset arrives as `cosmetics: {nameplate: null, name_font: null, preset: "ocean"}`.
  `nameplate` is unchanged by a preset, as by a flag: it is the picture banner (or the personal
  one), which clients without presets draw.
- **Wearing:** `preset` on `PUT /guilds/{g}/members/@me/cosmetics` and on
  `PUT /users/@me/cosmetics/everywhere`: a code sets, `null` clears, absent keeps.
  `MISSING_PERMISSIONS` when `feature_preset_banners` is off for the user (clearing is always
  allowed). The standing choice (`user_cosmetics_defaults`) holds it and applies it to
  communities joined later.
- **`GET /guilds/{g}/members/@me/cosmetics`** gains `preset` (the stored code or `null`) and
  `preset_displayed` (member cosmetics and preset banners both on for the caller).
- **Moderator reset:** no new field. `nameplate: true` takes the preset off with the banners,
  and an empty body takes everything off, as today **[our call, §14 D7]**. So a released
  client's "Reset banner and font" already clears a preset. The audit log entry gains a change
  on `preset`.

### 4.3 One of flag and preset

The server keeps at most one of `flag_banner` and `preset_banner` on a member row, in the one
function that builds the row (so a save, "everywhere", its job and the standing choice all
follow it) **[our call, §14 D3]**:

| The request carries | Result |
|---|---|
| `preset: "<code>"`, no `flag` key or `flag: null` | preset set, flag cleared |
| `flag: "<code>"`, no `preset` key or `preset: null` | flag set, preset cleared |
| both with a code | `INVALID_FORM_BODY` on `preset` |
| `preset: null` or `flag: null` alone | that one cleared, the other kept |

A released client that saves a flag therefore takes the preset off, which is what its user
asked for. A member who wore no preset sees no change at all in how `flag` behaves.

The own (personal) banner is not part of this rule on the server: as with flags, the client
turns "Wear it here" off when a preset is picked (§7.2).

### 4.4 Capability

- Discovery: `features.preset_banners` (`presetBannersAvailable()`: member cosmetics available
  and `feature_preset_banners` on for at least someone).
- READY: `preset_banners` in `gateway_features`, as an opt-in feature: the API names it in
  `enabled_gateway_features` and in `disabled_gateway_features` when off for everyone; the
  gateway adds the name to `opt_in_gateway_features/0`. A new name needs the new gateway.
- No identify bit, no new route, no new event.

### 4.5 Limits and the off switch

- Limit key `feature_preset_banners` (scope `user`, category `features`, a toggle, default 1
  in the stock and restricted defaults). 0 in every rule that mentions it: saves with a preset
  answer `MISSING_PERMISSIONS`, payloads built from then on carry none, discovery says `false`,
  READY drops the name. Choices stay stored.
- `feature_member_cosmetics` at 0 turns presets off too.
- The same caveat as flags: the gateway keeps the members it holds, so turning the limit off
  shows for held members only after they change or the gateway restarts.
- Saves count against the existing per-user limits. No new rate limit, no new constant but
  the list.
- No trait, no admin clear field, no community switch (§14 D5, D6).

### 4.6 Fixtures

`fork:packages/constants/fixtures/preset_banners/`: `codes.json` (the list, in order),
`discovery_features.json`, `ready_gateway_features.json`, `member_with_preset.json`,
`wear_request.json`, `wear_response.json`, `my_guild_cosmetics.json`, `README.md`. The client
vendors them byte for byte into `fixtures/cosmetics/presets/` with a `SOURCE` file of hashes,
as it does for flags.

### 4.7 What does not change

Every existing key, route, limit and bit. A request without `preset` is handled as today
except for the one row of §4.3's table (a flag save clears a stored preset). A member without
a preset is serialised byte for byte as before.

## 5. The catalogue

### 5.1 The twenty presets **[our call, §14 D8]**

Three groups, shown in this order. Codes are the wire's; names are what the picker shows.

| Code | Name | Look | Motion |
|---|---|---|---|
| **Gradients** | | | |
| `borealis` | Borealis | deep teal to green to violet, soft vertical curtains of light | flow |
| `sunset` | Sunset | indigo through magenta to warm orange, left to right | sheen |
| `ocean` | Ocean | navy to cyan, three faint wave lines along the bottom | flow |
| `ember` | Ember | near-black maroon with a red-orange glow rising from the lower right | flow |
| `forest` | Forest | dark pine to moss, a pale haze at the top right | sheen |
| `dusk` | Dusk | slate blue to dusty rose, diagonal | sheen |
| `grape` | Grape | plum to pink, a round glow at the right | sheen |
| **Patterns** | | | |
| `carbon` | Carbon | charcoal with a fine diagonal weave | sheen |
| `blueprint` | Blueprint | drafting blue with a thin pale grid, every fifth line stronger | none |
| `halftone` | Halftone | dots that grow towards the right, magenta on deep blue | none |
| `awning` | Awning | wide diagonal stripes in two close, muted tones of terracotta | none |
| `starfield` | Starfield | space navy, a faint violet cloud, scattered stars of three sizes | twinkle |
| `topo` | Contours | contour lines like a map, sand on dark olive | flow |
| `synthwave` | Synthwave | magenta to indigo sky over a grid receding to a horizon | sheen |
| **Tones** | | | |
| `graphite` | Graphite | neutral dark grey with a satin band | sheen |
| `crimson` | Crimson | deep red, darker towards the bottom left | none |
| `cobalt` | Cobalt | strong blue, darker towards the bottom left | none |
| `emerald` | Emerald | deep green, darker towards the bottom left | none |
| `gold` | Gold | brushed gold: a warm gradient with fine horizontal brushing | sheen |
| `pearl` | Pearl | warm off-white with a faint pink and blue iridescence | sheen |

Rules the catalogue follows, each pinned by a test (§10):

- **Nothing reads as a flag or an emblem.** No preset has three or more flat bands of
  different hues, no rainbow, no symbol, no text (§14 D9). Country and cause colours belong
  to flags, which a community can hide.
- **Muted, after Charles's note on the first flags ("not that bright").** Every preset's mean
  luma is between 0.10 and 0.60, except `pearl` (the one light tone, at most 0.80), and no
  colour stop has an OKLCH chroma above 0.19.
- **The interest is on the right.** The left 30 % of a row is dimmed and under the name;
  details (stars, lines, glows) are placed in the right two thirds.
- **No fine detail under 1.5 px at the row's size**, so nothing shimmers when the list
  scrolls.

Art checkpoint: the plan draws a contact sheet of all twenty in Dark and Light right after the
art task (the golden `preset_catalogue`) and shows it to Charles before the picker is built.
A change he asks for is an edit to a recipe (numbers and colours), not to the design.

### 5.2 How art is defined: a recipe, not a file

A preset is a `Recipe`: plain data in `crates/flaxative-ui/src/widgets/preset_banner/catalogue.rs`.
No bitmap, no SVG, no asset file, nothing downloaded.

```rust
pub struct Recipe {
    pub code: &'static str,          // the wire code
    pub name: &'static str,          // the picker's name (English, as country names are)
    pub group: Group,                // Gradient | Pattern | Tone
    pub base: Base,                  // Linear { angle, stops } | Radial { centre, radius, stops }
    pub overlays: &'static [Overlay],// at most 3: a pattern, its ink colour and alpha
    pub finish: Finish,              // satin band and corner shading, as factors
    pub motion: MotionKind,          // None | Sheen | Flow | Twinkle
}
```

- **Base.** 2 to 4 colour stops written as sRGB hex, interpolated in OKLab (a gradient between
  two saturated hues stays clean instead of passing through grey). About 30 lines of maths,
  written here; no dependency.
- **Overlays** are distance functions evaluated per pixel, from a closed set:
  `Stripes { angle, period, duty }`, `Grid { pitch, major_every }`, `Dots { pitch, grow }`,
  `Weave { pitch }`, `Lines { count, amplitude, wavelength }` (wave or contour lines),
  `Stars { seed, count }`, `Cloud { seed, scale }` (value noise, two octaves),
  `Rays { origin, count }` (the horizon grid), `Brush { seed }` (horizontal streaks),
  `Glow { centre, radius }`. Edges are smoothed over one texture pixel analytically; there is
  no supersampling. Positions that look random come from an integer hash of a seed in the
  recipe, so every machine draws the same stars.
- **Finish.** The flag banners' satin idea, weaker: a lighter band (at most +8 %) and corner
  shading (at most 12 %), as factors.
- **Dither.** Smooth dark gradients band at 8 bits over 464 px. The painter adds a fixed 8 × 8
  ordered dither of ±0.5/255 before rounding: deterministic, so goldens are stable.

One function draws every preset: `paint::shade(&Recipe, u, v, aspect) -> [f32; 3]`, and
`paint::render(&Recipe, width, height) -> Vec<u8>` (RGBA, opaque). A new preset is a new entry
in the list plus its code on the server (§4.1).

**Licences.** All twenty recipes are original to this project: colours and numbers chosen
here, under the repository's licence. Nothing is copied: no shader from a sharing site, no
gradient set, no texture. The hash and the value noise are written here from their textbook
definitions. If a later preset takes outside art or code, its source and licence go in the
`widgets/preset_banner` section of `crates/flaxative-ui/README.md`, and only a licence
`cargo deny` already allows may come in. The names are common words; `synthwave` and
`blueprint` name styles, not products.

### 5.3 Motion **[our call, §14 D10]**

Fourteen presets move, six do not (§5.1's table). Motion is quiet and only where a picture
banner would animate: on the hovered row after the banner dwell, and on the picker's samples;
never always-on (`media::member_banner_animates`' gates, unchanged).

Three kinds, all drawn by one shader **from the still's texture** (§6.4), each "at ramp 0 the
still exactly", looping every 6 s (flags loop in 4 s; these are calmer):

- **Sheen:** a soft light band (+8 % at most, 20 % of the width wide) crosses the row once per
  loop, leaning like the nameplate's satin.
- **Flow:** the picture is sampled through a slow two-wave displacement, at most 3 % of the
  height, so curtains, water and contour lines drift. Nothing moves in the left 25 % (under
  the name).
- **Twinkle:** pixels brighter than their surroundings (the stars) pulse by up to ±35 %, each
  cell of a 24 × 6 grid on its own phase.

Reduced motion, an unfocused window (unless "stay interactive"), the software renderer, a
failed pipeline and `FLUXER_NO_FLAG_WAVE=1` all draw the still, as for flags.

### 5.4 Light and dark, and the name's legibility

- A preset is drawn **as the picture of the picture-banner layer** (finding 3): the art fills
  the row, the row's dimming gradient darkens it (Light: lightens it) towards the left, the
  scrim lies behind the text, the corner ring rounds it. The name keeps 4.5:1 by the existing
  guarantee, which holds over a white picture in Dark and a black one in Light, so over every
  preset. A test still measures it on the drawn pixels of all twenty in both themes.
- **One art for both themes** **[our call, §14 D11]**: the layer adapts, the recipe does not.
  A dark preset in Light looks as a dark picture banner does there today.
- The sheen cannot break the guarantee: it stops at +8 % and the guarantee is for white.
- The other lines of a row (status, game) are not held to 4.5:1, as for picture banners; the
  test records each preset's worst value so it cannot get worse unnoticed.

## 6. Drawing (`widgets::preset_banner`)

### 6.1 Modules

| File | Holds |
|---|---|
| `catalogue.rs` | `Recipe` and the list; `get(code)`, `all()`, `groups()` |
| `paint.rs` | OKLab, the overlays, the dither, `shade`, `render` |
| `raster.rs` | `Key = (PresetCode, u32, u32)`, `Job`, `Done`, `Cache`, `Lookup { Ready, Pending, Unknown }` |
| `motion.rs` + `preset_banner.wgsl` | the uniform, the pipeline, the shader |
| `mod.rs` | `layer` / `layer_on`: the row layer |

### 6.2 Raster and cache

- Composed once per (code, texture size), at twice the row (`flag_banner::texture_for_row`, so
  at most 464 × 120), off the UI thread on the flags' pattern (at most 3 jobs, delivered as a
  UI message). The theme is not in the key (§5.4). A row costs about 55,000 pixels of simple
  maths: a millisecond or two *(estimated, §13)*.
- `Cache` in `media::State`: the 32 rasters wanted nearest the viewport plus 16 recently
  drawn, each at most 223 KB, so at most 10.7 MB in the worst case; in practice a few hundred
  KB, because every member wearing `ocean` at the same row height shares one raster.
- The picker's tiles (160 × 32, at 2x: 82 KB each, 1.6 MB for twenty) use the same cache and
  leave it when the picker closes.
- A code without a recipe is `Lookup::Unknown`: the row draws its picture banner. A raster
  that is not ready yet is `Pending`: the picture banner for that frame, as for flags.
- `render` never fails for a catalogue recipe; it is still wrapped (`catch_unwind`, a NaN
  check on the output) so a bad recipe in a future build draws the fallback.

### 6.3 The layer

`preset_banner::layer(banner, row, text_width, theme, opacity, motion)` draws what
`nameplate::layer` draws for a picture of the same pixels: the picture clipped to the row, the
scrim and dimming gradient (`nameplate::{dimming_at, fit_stops, scrim_alpha, dim_alpha}`), the
corner ring (`nameplate::corner_ring`). The art is made at the row's own aspect, so there is
no cover-scaling. `nameplate.rs` itself is not changed; a test pins that a still preset layer
and a picture-banner layer of the same pixels draw the same image.

### 6.4 Motion on the GPU

- The still: the raster as an image, on every renderer.
- Moving: iced's shader widget draws a quad textured with the same raster through
  `preset_banner.wgsl`, one draw per moving preset (in practice one: the hovered row, or the
  picker's two samples). Per frame only a 32-byte uniform changes: time, ramp, opacity, kind,
  and four parameters from the recipe.
- **No server value reaches the GPU.** The uniform is built from the client's own catalogue;
  the server chose only which entry.
- Its own pipeline (`PresetPipeline`, at most 4 textures), built under wgpu error scopes as
  the flag pipeline is; an error marks preset motion broken and the still is drawn from then
  on. It shares the flags' availability answer (`wave::available`) and environment switch.
  `wave.rs` and `flag_banner.wgsl` are not changed: no flag golden may move.
- The animation clock runs only while a flag or a preset actually moves on the GPU.

The alternative, re-evaluating the recipe in the shader each frame (richer motion: the stars
could drift, the curtains re-form), needs every preset written twice, in Rust for the still
and the goldens and in WGSL, kept in agreement. Not in this design (§14 D10).

## 7. Client rules

### 7.1 Capability, gates, precedence

- **Capability.** `Session::preset_banners` is the last **live** READY's answer, under the
  flag banners' rule: never from discovery or a cached READY, kept across a disconnect, false
  after logout and when the instance changes. `preset_banners_live()` adds "the gateway is
  live on that READY's connection". `App::preset_banners_shown()` / `preset_banners_live()`
  add member cosmetics. Without it: no section, no `preset` sent, none drawn even when a
  payload carries one.
- **Gate.** `effect::gate_presets`, after `gate_switches` in `App::run`: unless live,
  `SetCosmetics.preset` is stripped (`strip_preset_fields`); a request left with nothing is
  dropped and answered as failed (`PRESETS_NOT_AVAILABLE`). The picker does not rely on it: a
  preset part waits (buttons off, draft kept) while not live.
- **Row precedence.** With "Show member name styles" on: the flag, when the member has one,
  flags are shown and its art is ready; else the preset, when the member has one, presets are
  shown and the code has a recipe; else the picture banner, exactly as today. The server
  never sends both (§4.3); the order only settles a payload that does.
- **Server data never panics the client.** `preset` is lenient: absent, `null`, a wrong type
  or a string that is not a code's shape reads as none; an unknown code is carried and draws
  the fallback.
- **`PresetCode`** in `fluxer-proto`: fixed bytes, `Copy`, a `Debug` that prints
  `PresetCode(..)` so that no log pairs a member with a choice (the flags' rule, kept for
  consistency).

### 7.2 The picker

Both hosts gain one section, **"Built-in banners"**, between the "Flag" section (or the "Your
banner" card, or the sample rows, whichever is last) and "Name banner":

```text
Built-in banners                                   [Remove built-in banner]
Drawn by Flaxative. People on other apps see the banner below instead.
[ Borealis ] [ Sunset ] [ Ocean ] [ Ember ]        tiles as the banner tiles: 160 x 32,
[ Forest   ] [ Dusk   ] [ Grape ]                  the art with the name on it; a new
[ Carbon   ] [ Blueprint ] [ Halftone ] ...        line starts at each group
[ Graphite ] [ Crimson ] [ Cobalt ] ...
```

- **Open, not folded** **[our call, §14 D13]**: twenty tiles are five or six lines of the
  sheet; choosing by eye is the point. The tiles are stills, unmarked, as every tile is.
- **Per community or everywhere, as every other name style choice**: in "Edit community
  profile" (opened from the community's or the own member's menu, where flags are picked)
  "Save" sets it for that community; "Use in all communities" sends the preset shown to the
  standing choice; Settings → Profile's "Name style" card works as it does for flags.
- **One first choice.** The member wears one of a flag, a preset, their own banner, or none.
  Picking a preset clears the draft's flag and turns "Wear it here" off; picking a flag clears
  the preset; turning "Wear it here" on clears both. "Save" sends the draft's `preset`, and
  `flag: null` beside it when a flag was worn and flags are live (the server would clear it
  anyway). "Remove built-in banner" then "Save" sends `preset: null`. The footer's "Remove"
  takes the preset off with the rest.
- **The banner tiles keep their meaning**: the picture chosen there is what shows where the
  first choice does not, which now includes "on other apps".
- **The samples** preview the picked preset on both rows, moving while banners may animate.
- **Not displayed** (`preset_displayed: false`, or the capability gone while the sheet is
  open): "Built-in banners aren't shown right now. Members see the banner below instead." as
  real text under the title, and the samples preview the picture banner.
- **Refused** (`MISSING_PERMISSIONS` on a save with a preset): the flags' pattern, "Built-in
  banners aren't available to you here." with "Save without it".
- The moderator's menu row keeps its text: a preset is a banner, and "Reset banner and font"
  takes it off (§4.2).

New strings: "Built-in banners", "Remove built-in banner", the two explanation lines, the
refusal and its button, and the twenty names. They follow whatever the `settings` branch uses
for strings when the work starts.

### 7.3 Devserver

`[cosmetics] preset_banners = true` advertises the feature (discovery and READY), takes
`preset` on both wear routes with the server's rules (the list from the vendored `codes.json`,
§4.3's table, `preset` and `preset_displayed` on the GET, `nameplate: true` and `{}` clearing
it). Scenario `cosmetics_presets` (`extends = "cosmetics_flags"`): members wearing presets, a
flag, a picture, and one unknown code.

## 8. Privacy, safety, cost

- **Nothing is requested to draw a preset**: no media proxy, no CDN, no font or image. A
  preset tells the server nothing a picture banner does not.
- A member's preset is visible to whoever can see the member, as their banner is. Logs name
  no member with a code, on either side (the flag rule).
- **Who pays.** Server: a short string on member rows that are read anyway, about 20 bytes on
  each wearer's payload, no job, no storage, no media. Client: about 2 ms of CPU per
  (preset, row height) the first time, at most 10.7 MB of rasters in the worst case, one extra
  draw while a preset moves. A preset is cheaper than the picture banner it replaces (no
  download, no decode, no animated frames).
- **Hostile input.** The only server-controlled value is the code, checked by shape, then
  looked up in a fixed table. It never becomes a path, a URL, a shader parameter or a size.
- **Old clients and other apps** ignore the unknown key and draw the picture banner or none
  (`MemberCosmetics` is lenient on unknown keys in every released build; flags came in the
  same way).

## 9. Compatibility and rollout

| Combination | Result |
|---|---|
| new client, server without the feature | no section, nothing sent, today's client |
| old client, new server | never sends `preset`; ignores it in payloads; its flag save clears a stored preset (§4.3); its moderator reset clears presets with the banner |
| new API, old gateway | READY does not list `preset_banners`; new clients offer nothing on that connection |
| old API, new gateway | the session data has no opt-in; READY does not list it |
| old and new API pods side by side | an old pod ignores `preset` in a save (200, nothing written) and builds payloads without it; visible only while the deploy rolls, and only to clients whose READY listed the feature |

- The client half merges and ships without the server half: it draws today's client until a
  READY lists the feature.
- **Rollback, server:** re-pin the previous images. The column survives the old code's writes
  (the key-value backend merges a row's columns); payloads lose every preset; discovery and
  READY stop offering it, so new clients stop sending it. Rolling forward shows every stored
  choice again. No data step either way.
- **Rollback, client:** the feature is behind the capability; a build without it is today's.
  Motion alone can be dropped (the plan's last drawing task): presets then ship still.

## 10. Tests and goldens

Everything runs offline. No test contacts `fluxer.forked.io` or any real server.

| Where | What |
|---|---|
| Fork packages (vitest) | the list (sorted by group order, unique, every code matches the pattern, none is a flag code's shape); schemas (set, clear, keep, refusals, the response key only when set); limit defaults |
| Fork API (vitest, in-memory harness) | wear and clear; §4.3's table row by row; "everywhere" and the standing choice on a later join; the GET; reset with `nameplate: true` and `{}`; feature off for a user and for everyone; payload shape; a member without a preset serialised as before; discovery; OpenAPI |
| Fork gateway (eunit) | `preset_banners` listed only with the opt-in and without the disable |
| `fluxer-proto` | vendored fixtures and their hashes; lenient parsing; request shapes byte for byte; a member without a preset round-trips as before; every server code parses |
| `fluxer-devserver` | advertising, the routes, §4.3, the GET, the reset |
| `flaxative-core` | capability rule; row precedence; the gate; the draft's one-first-choice rule; no preset request without the capability |
| `flaxative-ui` | every recipe renders at three sizes, twice, to the same bytes, with no NaN; the catalogue rules of §5.1; the catalogue equals `codes.json`; contrast on drawn pixels, all twenty, Dark and Light; a still layer equals a picture layer; motion gates; ramp 0 is the still; the shader validates (naga); software renderer and broken pipeline draw the still; the cache's bounds; the picker section |
| `apps/flaxative` | end to end against the devserver; an upstream server gets no `preset` |

Goldens, each in Dark and Light, drawn on lavapipe by the main session:

| Golden | Shows |
|---|---|
| `preset_catalogue` | the contact sheet: all twenty as member rows with a name and a status line, in group order (the art checkpoint) |
| `member_list_presets` | a member list mixing presets, a flag, a picture banner and an unknown code (its picture banner), nothing hovered |
| `cosmetics_picker_presets` | "Edit community profile" with the section open, `ocean` picked, both samples previewing it |
| `settings_name_style_presets` | Settings → Profile's "Name style" card with the section |

No existing golden changes: every existing scene runs without the capability.

## 11. Upstream sync notes (the fork)

A new section "Fork protocol: preset banners" in `fork:.forgejo/SYNC-NOTES.md`, to re-check on
every upstream merge, listing: the limit key `feature_preset_banners` (in `LIMIT_KEYS`,
`LIMIT_KEY_SCOPES`, `LimitConfigMetadata.ts`, `LimitDefaults.ts`); the constants
(`PRESET_BANNER_CODES`, `PRESET_BANNER_CODE_PATTERN`, `isPresetBannerCode`); the column
`guild_members.preset_banner` in `GuildTypes.ts`, `models/GuildMember.ts`, the two new-member
writers and `tools/dev/cassandra_target_schema.json` (**merge member row writers by hand**, as
for `flag_banner`); `preset` on `MemberCosmeticsUpdateRequest` and `MemberCosmeticsResponse`,
`preset` / `preset_displayed` on `MyGuildCosmeticsResponse`; `features.preset_banners`; the
standing choice's field; the one-of rule in the row builder; `preset_banners` in
`opt_in_gateway_features/0` and `ENABLED_GATEWAY_FEATURES`; the fixtures directory (changed
only together with the client). Upstream has no member cosmetics at all, so the risk at a
sync is a conflict in the member row writers and the registration lists, not a clash of
meaning. The deploy notes are `fork:.forgejo/DEPLOY-preset-banners.md`.

## 12. Parity and documents

- `docs/parity/member-cosmetics.md`: a section "Preset banners": "Flaxative and fork addition,
  not in upstream".
- `docs/parity/settings.toml`: no entry (no setting; "Show member name styles" covers them).
- `docs/acceptance/preset-banners.md`: §2's ten items as Charles's steps.
- READMEs of the five crates touched; `docs/screenshots/README.md`; one CHANGELOG highlight.

## 13. Risks and what could not be verified

- **Taste.** Twenty looks described in words are not twenty looks approved. The first flags
  needed a restyle after Charles saw them. The contact sheet comes early for that reason, and
  recipes are data.
- **Paint time** (about 2 ms a raster) is an estimate from the pixel count *(unverified)*; the
  work is off the UI thread whatever it is.
- **Banding and shimmer** depend on the real monitor; the dither and the 1.5 px rule are the
  guards, the contact sheet and Charles's screens the check.
- **The twinkle's "brighter than its surroundings" test** in the shader is the least certain
  piece of motion; if it reads badly, `starfield` falls back to sheen (a one-word recipe edit).
- **Float differences between machines.** `shade` uses `sin`, `cos`, `powf`; the last bit can
  differ between platforms. Goldens are drawn in one container and compared with the suite's
  tolerance; the "same bytes twice" test is per machine.
- **Old clients' leniency on unknown cosmetics keys** was read at `origin/settings` and argued
  from flags having shipped the same way; released builds were not run *(unverified)*.
- **The flag save's new side effect** (§4.3) is the one change to an existing request's
  behaviour. It only fires for a member who wears a preset, which no member does before this
  ships.
- **Other feature branches of the fork** append to the same registration lists; merges keep
  both sides.
- **The move to GitHub.** Both repositories have GitHub copies with rewritten history; nothing
  of this work is pushed there by an agent (the plan's constraints).

## 14. Decisions

Charles's three decisions are in §0. The rest are **[our call]**: the recommended answer
first, then the alternative he may choose.

- **D1 — Names.** Field `preset`; column `preset_banner`; capability `preset_banners`; limit
  key `feature_preset_banners`; picker title "Built-in banners". *Alternative:* "Presets" as
  the title (shorter, less clear to someone who has not read this).
- **D2 — The server knows the list** and refuses other codes, as for flags. A new preset is a
  constant on the server, a recipe in the client and a deploy of each. *Alternative:* the
  server checks only the code's shape, so a new client release can add presets alone; any
  member could then store any 16-character word in their payload, which no client draws.
- **D3 — One of flag and preset, kept by the server** (§4.3). *Alternative:* allow both and
  draw the flag over the preset's colours; a new look to design, and old clients' saves would
  leave stale combinations.
- **D4 — A preset is a first choice, like a flag**, not a kind of picture banner: `nameplate`
  stays the fallback that other apps and old builds draw. *Alternative:* a preset replaces
  the picture banner (clears `nameplate_id`); old builds would then show nothing for a preset
  wearer.
- **D5 — No community switch.** Presets are abstract; a community that wants plain rows has
  per-member resets, and each viewer has "Show member name styles". *Alternative:* a
  `nameplate_flags` bit `HIDE_PRESETS` (32) with the mask, a "Show built-in banners" switch in
  Moderation and a display walk as flags have: roughly one more server task and one more
  client task. It can be added later without breaking anything.
- **D6 — No per-user trait and no admin "clear" field.** There is nothing to moderate in a
  gradient; the limit key turns the feature off for a rule's users or for everyone.
  *Alternative:* `no_preset_banners` and the clear field `preset_banner`, with its enforcement
  message in 43 locales, as flags have.
- **D7 — The moderator reset needs no new field**: `nameplate: true` and the empty body take
  the preset off. *Alternative:* `preset: true`, as `flag: true`; old clients' resets would
  then leave presets on.
- **D8 — Twenty presets** in three groups (§5.1), approved from the contact sheet.
  *Alternative:* sixteen (drop `awning`, `halftone`, `forest`, `pearl`) or twenty-four (add
  `mint`, `chevron`, `rose`, `confetti`).
- **D9 — No rainbow, no stripes of several hues, no symbols.** Anything that reads as a flag
  or a cause belongs to a feature a community can hide. *Alternative:* add a `prism` preset
  (a soft spectrum); then D5's switch should come with it.
- **D10 — Motion on hover, from the still's texture, three kinds, fourteen of twenty** (§5.3,
  §6.4). *Alternatives:* no motion at all (drop the plan's motion task); or fully procedural
  per-frame shaders (richer, every preset written twice).
- **D11 — One art for both themes.** *Alternative:* a Light variant per recipe (lighter
  stops), doubling the art to review.
- **D12 — A fixed catalogue, no user-chosen colours.** *Alternative, as a follow-up:* a
  "custom" preset carrying two colours and a pattern id on the wire.
- **D13 — The section is an open grid**, placed above "Name banner". *Alternative:* folded
  behind "Choose a built-in banner…", as the flag list is.
- **D14 — Its own GPU pipeline**, sharing only the flags' availability answer. *Alternative:*
  generalise `wave.rs` to serve both; less code, but it touches the flag path and its goldens.
- **D15 — The preset code's `Debug` hides the code**, as `FlagCode`'s does, though a gradient
  is not sensitive. One rule for every worn code is easier to keep than two.
- **D16 — English names**, as the flag list's country names are. They join the app's
  translation mechanism when it lands.

## 15. Questions for Charles

Each has a recommended answer; the plan builds the recommendation unless he says otherwise.

1. **The catalogue.** Twenty presets as listed in §5.1, adjusted after you see the contact
   sheet? *Recommended: yes.* (D8)
2. **Flag and preset together?** *Recommended: no, one or the other; picking one takes the
   other off.* (D3)
3. **Should a community be able to hide built-in banners**, as it can hide flags?
   *Recommended: not now; they are abstract, and it can be added later.* (D5)
4. **Motion.** A quiet movement on hover for fourteen of them (sheen, flow, twinkle), never
   always-on? *Recommended: yes.* (D10)
5. **Adding presets later needs a server deploy as well as a client release** (the server
   checks the list). Acceptable? *Recommended: yes; the alternative lets any text be stored.*
   (D2)
6. **A rainbow or "pick your own colours" preset?** *Recommended: neither in this round; own
   colours as a follow-up.* (D9, D12)
