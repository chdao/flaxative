# Graphics help in the client — design

Date: 2026-12-01. Status: proposal, not built. Asked by Charles (2026-12-01): "one thing that's
missing in the client is the format for all the graphics, banners etc, and explanation on how
to create them". The user-facing guide is `docs/guides/graphics.md`; this spec is how the client
itself tells people what it says.

Server references are to the fork's `origin/main` at `76f585427`; client references to
`settings` at `79fb569e8`.

## Decisions for Charles

1. **Where the "How to make one" help lives.** Recommendation: **bundled help sheets** in the
   client (one short page per kind, compiled in with `include_str!` and rendered with the message
   markdown renderer `widgets::rich_text::parse_message`), with a "Full guide" link at the bottom
   to `docs/guides/graphics.md` on the Forgejo. It works offline, matches the client version that
   validates, and needs no new dependency. The alternative (a link only) is cheaper but opens a
   browser for a 6-line answer and shows docs that may not match the installed client.
2. **Client-side checks of pixels, frames and length** before upload. Recommendation: **yes, for
   name banners** (the client already decodes the file for its preview, so it can read the frame
   count and total delay and refuse "9.2 s, the limit is 8 s" before an 8 MB upload and a
   server-side conversion), and for role icons when they are built (32 to 1024 px). Not for
   other kinds: the server does not check their pixels.
3. **Hint values: defaults or the instance's.** Recommendation: **the instance's**, resolved from
   the limit document the client already reads (`avatar_max_size`, `nameplate_upload_max_size`,
   the cosmetics catalogue's `upload_max_bytes`), falling back to the server defaults; the hint,
   the check and the refusal all read the same resolved value.
4. **Safe-area overlay default.** Recommendation: **off**, a small "Show safe area" toggle under
   every preview, remembered per kind in view state (not a setting, so no parity entry).
5. **Crop steps for banners.** The original's 16:9 community banner crop and a profile banner
   crop are not built (`overview.rs:36-37`). Recommendation: **not now**; the overlay over the
   as-picked preview answers "what will be cut" for far less work. Revisit if users ask.

## 1. Goal

Every upload control in the client says, before the user picks a file, what it takes; every
refusal names the limit and the file's own value; every control offers a "How to make one" sheet;
every preview can show what part of the picture is covered, dimmed or cut. All of it comes from
one table in code, so the words cannot drift from what the client checks.

Non-goals: building uploads the client lacks (emoji, stickers, role icons, splash, per-community
avatar and banner); changing the server.

## 2. What the client has today

Every place a user hands the client a picture or a sound, what it says about the requirements,
and how a refusal reads.

| # | Control | Where | What it says today | Checks before sending | Refusal text |
|---|---|---|---|---|---|
| 1 | Settings → Profile → *Change avatar* | `crates/fluxer-ui/src/screens/settings/profile.rs:99`, drawn `:1089` | nothing until the crop step: *"…The recommended minimum size is 256×256 pixels."* (`:123`) | size against `avatar_max_size`, format list, animated without `feature_animated_avatar` (`crates/fluxer-core/src/profile_edit/images.rs:58-82`) | *"Avatar file is too large. Choose a file smaller than 10MB."*, *"That image is invalid. Try another one."*, *"Animated avatars (GIF, APNG, WebP) are not available on this instance…"* (`images.rs:122-141`) |
| 2 | Settings → Profile → *Change banner* | `profile.rs:103`, drawn `:1109`; *"Profile banners are not enabled on this instance."* when not granted (`:1121`) | nothing about size or shape | grant, size, format (`images.rs:58-82`) | *"Banner file is too large…"*, *"Profile banners are not enabled on this instance."* |
| 3 | Community settings → Overview → *Upload icon* | `crates/fluxer-ui/src/screens/entity_settings/guild/overview.rs:79`, drawn `:882`; crop text `:110` | crop step's 256×256 line only | size (account's `avatar_max_size`), GIF/APNG without ANIMATED_ICON, format (`crates/fluxer-core/src/admin/guild.rs:1234-1270`) | alert *"Image couldn't be used"* (`IMAGE_REFUSED`, `guild.rs:58`) with *"Icon file is too large…"* or *"Animated icons require the ANIMATED_ICON community feature."* |
| 4 | Community settings → Overview → *Upload banner* | `overview.rs:89`, drawn `:931`; 240×135 preview `:128-129` | nothing | as #3 with ANIMATED_BANNER | as #3 |
| 5 | Community settings → Banners → *Upload banner* | `crates/fluxer-ui/src/screens/entity_settings/guild/banners.rs:75`, drawn `:563` | after picking: *"Cut to 5:1 from the middle, as members will see it."* (`crates/fluxer-ui/src/screens/main/banner_upload.rs:54`) | type list, size against the catalogue's `upload_max_bytes` (`banner_upload.rs:133-145`) | *"Banner file is too large. Choose a file smaller than 8MB."*; the server's texts for frames, length, megapixels and size after conversion, verbatim (`crates/fluxer-core/src/cosmetics/actions.rs:104-106`) |
| 6 | *Your banner* card → *Upload banner…* / *Replace…* | `crates/fluxer-ui/src/screens/main/personal_banner.rs:60`, tile `:585-600` | the tile is 320×64 and says nothing else; after picking: *"Preview of your banner, cut to 5:1 from the middle"* (`banner_upload.rs:56`) | as #5 | as #5 |
| 7 | Group settings → *Change icon* / *Upload icon* | `crates/fluxer-ui/src/screens/main/dms/group_settings.rs:61-62`, drawn `:637`; crop text `:76` | crop step's 256×256 line only | format (still only), 10 MB (`crates/fluxer-core/src/chat/dms.rs:276-287`) | *"Icon file is too large…"* / invalid image |
| 8 | *Create a community* → *Upload icon* | `crates/fluxer-core/src/invites.rs:2488-2494`, modal `crates/fluxer-ui/src/screens/main/modals/add_guild.rs:171` | nothing | as #7 | *"Animated icons are not supported when creating a new community. Use a static image."* — also shown for a file that is **not an image at all** (`invites.rs:2547-2556`, `IconRefusal::Unsupported`) |
| 9 | Soundboard → *Upload a sound* → *Browse…* | `crates/fluxer-ui/src/screens/main/soundboard/upload.rs:34-37` | *"Path to an MP3, OGG, M4A or WAV file, or drop one here"* | trimmer to 30 s and 20 MB (`trimmer.rs:56-61`), name, room left | store's `UploadError` texts |
| 10 | Settings → Voice & video → *Entrance sound* | `crates/fluxer-ui/src/screens/settings/voice_video/entrance.rs:65`, types `:94-96` | nothing about length | trimmer to 5.2 s and 1 MB, mono (`trimmer.rs:65-70`) | store's texts |
| 11 | Composer → *Upload file*, drag and drop, paste | `crates/fluxer-ui/src/screens/main/composer/plus_menu.rs:38` | nothing | `max_attachment_file_size`, 10 per message (`crates/fluxer-core/src/chat/state.rs:121-143`) | *"File size too large"* modal (`modals/upload_errors.rs`) |
| 12 | Community settings → Tag → *Badge* | `crates/fluxer-ui/src/screens/entity_settings/guild/tag.rs:47-55` | an emoji grid, no upload: fine as it is | | |

Not in the client yet (the server has them): emoji, stickers, role icons, invite splash,
per-community avatar and profile banner, webhook avatars. They take a row of the table (§3) when
they are built.

Two surprises worth fixing on the way (§6): the refusal in #8 calls a non-image "animated", and
`CatalogueLimits::DEFAULT_UPLOAD_MAX_BYTES` is 4 MiB (`crates/fluxer-proto/src/models/cosmetics.rs:496`)
while the server's default `nameplate_upload_max_size` is 8 MiB
(`packages/constants/src/CosmeticsConstants.ts:6`).

## 3. One table: `fluxer_core::graphics` [proposal]

A new module in `fluxer-core` (pure data, no I/O) holds one `GraphicSpec` per kind:

```text
pub enum GraphicKind { Avatar, ProfileBanner, NameBanner, CommunityIcon, CommunityBanner,
                       GroupIcon, NewCommunityIcon, SoundboardSound, EntranceSound }

pub struct GraphicSpec {
    kind: GraphicKind,
    label: &'static str,                 // "Name banner"
    size: SizeRule,                      // Exact(640, 128) | Square { best: 512 } | Ratio { w, h, best_width } | Free
    min_source: Option<(u32, u32)>,      // NameBanner: (320, 64)
    formats: &'static [MediaType],       // checked, and shown as "PNG, JPEG, WebP, GIF"
    animated: AnimatedRule,              // Never | Always | Feature(&'static str) | GuildFeature(&'static str)
    max_bytes: LimitSource,              // Limit { key: "avatar_max_size", default: 10 MiB } | Catalogue | Fixed(..)
    max_frames: Option<u32>,             // NameBanner: 150
    max_duration: Option<Duration>,      // NameBanner: 8 s; sounds: 30 s / 5.2 s
    stored_max_bytes: Option<u64>,       // NameBanner: 5 MiB (shown in the help only)
    safe_area: Option<SafeArea>,         // §5
    help: HelpPage,                      // §4
}

pub fn spec(kind: GraphicKind) -> &'static GraphicSpec;
pub fn resolved(kind: GraphicKind, session: &Session, catalogue: Option<&Catalogue>) -> Resolved;
pub fn hint(resolved: &Resolved) -> String;          // "640×128, PNG/WebP/GIF, up to 8 MB, 8 s"
pub fn check(resolved: &Resolved, file: &FileFacts) -> Result<(), Refusal>;
```

- `FileFacts` is what the client knows of a picked file: its `FileRef` (type, size) and, where
  the UI has decoded it for the preview, `width`, `height`, `frames`, `duration`. The decode
  happens in `fluxer-ui` off the UI thread, as `banner_upload::decode_preview` does today; only
  the numbers reach `fluxer-core`.
- The existing checks become calls to `check`: `profile_edit::images::check`,
  `admin::guild::image_value`, `chat::dms::check_group_icon`, `banner_upload::refusal`. Their
  order of checks stays the original's where the parity docs pin it.
- A unit test walks every `GraphicKind` and asserts that the hint names each limit `check`
  enforces (bytes, formats, frames, length), so a new rule cannot be added without its words. A
  second test pins the defaults against the server's constants as recorded in the guide's source
  list (a change on the server shows up as a failing test with the citation to re-read).
- `docs/guides/graphics/check_graphic.py` is the guide's copy of the same numbers; the test above
  names it in its failure message so both are updated together.

## 4. The words

### 4.1 Hint beside every control [proposal]

One muted line (13 px, `text::muted`) under or beside the button, from `graphics::hint`:

| Kind | Hint (defaults shown) |
|---|---|
| Avatar | Square, 512×512 or larger. PNG, JPEG, WebP or GIF, up to 10 MB. |
| Profile banner | 20:7, 1200×420. PNG, JPEG, WebP or GIF, up to 10 MB. |
| Name banner | 640×128. PNG, JPEG, WebP or GIF, up to 8 MB; animations up to 8 s and 150 frames. |
| Community icon | Square, 512×512. PNG, JPEG, WebP or GIF, up to 10 MB. |
| Community banner | 16:9, 960×540 or larger. PNG, JPEG, WebP or GIF, up to 10 MB. |
| Group icon, new community icon | Square, 512×512. PNG, JPEG or WebP, up to 10 MB. |
| Soundboard sound | MP3, OGG, M4A or WAV, up to 30 s. You can trim it next. |
| Entrance sound | MP3, OGG, M4A or WAV, up to 5.2 s. You can trim it next. |

"GIF" is dropped from the list when animation is not allowed for the account or community, and
the animation clause is dropped when it does not apply. The banner card's 320×64 empty tile
(#6) carries the hint as its second line.

### 4.2 Refusals that name the limit and the value [proposal]

A refusal says which limit, the file's value, and what to do, then offers the help sheet:

- *"This file is 12.4 MB. Name banners can be up to 8 MB."*
- *"This animation is 9.2 s long and has 184 frames. Name banners can be up to 8 s and 150
  frames: trim it or lower its frame rate."* (client-side, Decision 2)
- *"This is a GIF, which moves. Animated icons need the ANIMATED_ICON community feature; use a
  still picture."*
- *"This file isn't a picture the server takes (PNG, JPEG, WebP or GIF)."* — replaces the
  "animated" text for a non-image in #8.
- Server refusals the client cannot predict keep the server's words (they already name the
  limits, e.g. `NAMEPLATE_TOO_LARGE_AFTER_CONVERSION`) and gain the "How to make one" link.

Where the original's exact text is pinned by parity (`docs/parity/profile.md`, `serveradmin.md`),
the new sentence is the alert's message and the original's title stays; the parity entry records
the deviation as a Flaxative addition.

### 4.3 "How to make one" [proposal]

A text button *How to make one* after the hint opens a sheet (the existing `widgets::modal`, the
"medium" size) with the kind's help page: the spec box (generated from the table, not written in
the page), the safe-area picture (§5, drawn by the client), and the page's own text: what people
see, three or four steps for GIMP/Krita, the one ffmpeg line for that kind, and "Full guide" which
opens `https://git.forked.io/charles/fluxer-native/src/branch/main/docs/guides/graphics.md`
through the external link warning (`modals/external_link.rs`).

Pages live in `crates/fluxer-ui/help/graphics/<kind>.md`, compiled in with `include_str!`, written
in the message markdown the renderer understands (headings, lists, bold, code blocks; no tables,
no images). They are excerpts of the guide; a test checks that each code block in a help page
appears verbatim in `docs/guides/graphics.md`, so a command is tested in one place.

## 5. Safe-area overlay [proposal]

Under every preview that has a `SafeArea`, a toggle *Show safe area*. On, the preview draws over
the picture, in theme colours:

| Kind | Preview | What the overlay draws |
|---|---|---|
| Name banner | 320×64 (`banner_upload.rs:50-51`) | the row's real drawing instead of a grey box: the dimming gradient and scrim from `widgets::nameplate` (`nameplate.rs:70-96`) with a sample avatar and the user's own name; dashed lines for the one-line crop (top and bottom 12 px of 128) and the three-line crop (left 73 px) |
| Profile banner | the profile card preview in Settings → Profile | the avatar circle is already drawn there; the overlay adds the 20:7 crop frame of the profile window |
| Community banner | 240×135 (`overview.rs:128-129`) | the top 56 px header band (`tokens.rs:673`) with the community's name, the 40 px shade (`sidebar.rs:106-109`) |
| Avatar, icons | the crop step's round mask | already there; add the presence dot's position for avatars |

The geometry is not duplicated: `SafeArea` holds the fractions (`FADE_END`, the row heights, the
header height) by reading the same constants the views draw with.

## 6. Fixes found on the way (each its own issue, label `bug`)

1. `CatalogueLimits::DEFAULT_UPLOAD_MAX_BYTES` is 4 MiB; the server default is 8 MiB. Only used
   before the catalogue arrives, but the hint must not say 4 MB.
2. `icon_refusal_text` maps `IconRefusal::Unsupported` (not an image) to the "animated" sentence
   (`invites.rs:2549-2551`).
3. The member cosmetics spec (`2026-11-25-…member-cosmetics-design.md` §5.2) says 4 MiB upload,
   1.5 MiB stored, quality 85; the server ships 8 MiB, 5 MiB and quality 95
   (`CosmeticsConstants.ts:6, 18`, `NameplateImageService.ts:60`). Amend the spec.
4. The group icon check refuses GIF and APNG (`dms.rs:71-80`) while the server stores animated
   group icons (`fluxer_api/src/api/channel/services/channel_data/GroupDmUpdateService.ts:128-138`). Parity with the original, so not a bug; noted
   in the guide.

## 7. Order of work

1. `fluxer_core::graphics` with the table, `hint`, `check`, tests; the four existing checks call
   it (one crate; no UI change).
2. Hints under the controls (#1–#10) and the clearer refusals (one task in `fluxer-ui`).
3. Help sheets and the pages (one task).
4. Safe-area overlay, name banner first.
5. Client-side frame and length check for name banners (Decision 2), in the existing preview
   decode.

Screenshots for 2–4 are drawn in the `fluxer-native-shots:u2204` image only.
