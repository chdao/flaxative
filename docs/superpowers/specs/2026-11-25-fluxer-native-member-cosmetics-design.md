# Member cosmetics: name banners and name fonts — design

Date: 2026-11-25. Status: **Approved by Charles 2026-11-25, open questions at their defaults**; §5.7 changed
the same day by his rule "the server emits the capability, the client never pokes servers that do
not have it". Plan: `docs/superpowers/plans/2026-11-25-fluxer-native-member-cosmetics.md`. Supersedes the "community banner" route of
fluxer-native #1414 and builds on #1413 (game-activity block). Covers both halves: the server fork
(`git.forked.io/charles/fluxer`) and Flaxative (`charles/fluxer-native`).

Decisions are marked like this:
- **[Charles]** means Charles decided it, and it is binding.
- **[our call]** means the orchestrator or this design chose it. Charles may overrule it.

Paths:
- Server paths are relative to the fork's current `main`, `a654f1286`. That is checked out in
  `~/src/fluxer-activities`, and it is the code deployed as `2026.1120.185209-sb.a654f1286`.
  `~/src/fluxer-soundboard` holds an older `main`. Only its soundboard commit `bcfed66b0` is used
  here, as the model.
- Client paths are relative to `origin/settings` of `~/src/fluxer-native`.

---

## 1. Intent and why

Charles wants members to be able to dress up their row in a community's member list (the right
column), the way another chat service does with "nameplates" and "display name styles":

- A **banner** behind the row. It is anchored right and fades toward the name. It is still by
  default and **animates only while the row is hovered**.
- A **font** for the member's own name, which everyone sees.

The point is personality without noise. The list must stay readable, cheap to draw with hundreds of
rows, and safe against abuse. The banner set must be able to grow without a client release.

## 2. Goals, non-goals, anti-goals

**Goals**
- G1: A member picks a banner and a name font **per community**, with a "set everywhere" action.
  **[Charles]**
- G2: Banners live **on the server**, so the set changes without a client update. **[Charles]**
- G3: The instance admin manages instance banners and fonts on an admin page. Community admins
  upload banners for their community. **[Charles]**
- G4: **A banner uploaded by a community can be worn in any community** by a user who may wear it.
  **[Charles, correction of 2026-11-25]**
- G5: The member list stays legible in Dark and Light, and stays smooth with 1,000 rows. Animation
  happens only on hover.
- G6: Servers without the feature, the original web client, and older Flaxative builds keep working
  untouched. They simply show nothing.

**Non-goals (out of scope here)**
- Tags (a community tag badge next to the name) are parked. **[Charles]**
- A "New Player" style badge is not wanted. **[Charles]**
- The global-profile banner, per-community avatar, bio and pronouns, which are #1414 part 2. These
  are separate features. This design does not need "Edit community profile" to exist, but it adds
  the entry point (§5.8).
- Showing cosmetics in the original web client.
- Paid or premium gating. The instance's limit config can gate the feature later (§5.1).

**Anti-goals (things this must never do)**
- Fetch anything from a host other than the instance's own media host.
- Let a font or banner make a name unreadable, invisible, or look like someone else's name without
  a moderator being able to undo it.
- Expose anything about a private community, such as its id, name or member list, to people who
  only see a member wearing that community's banner.
- Panic or hang the client on bad server data (CLAUDE.md: "Server data must never panic the
  client").

## 3. What exists today

### 3.1 Server fork (TypeScript API, Erlang gateway, Rust media proxy, Rust admin panel)

**Database and schema changes.** The database is Cassandra.
- The target schema is the JSON file `tools/dev/cassandra_target_schema.json`. The API applies it
  additively at startup with `CREATE TABLE IF NOT EXISTS` and `ALTER TABLE … ADD`, under a KV lock
  (`fluxer_api/src/api/database/CassandraSchemaStartup.ts:123-143`).
- A new table or column is one JSON entry plus a `defineTable` in `fluxer_api/src/api/Tables.ts`
  and a row type in `database/types/*.ts`. The soundboard did exactly this for
  `guild_soundboard_sounds`.
- There are no hand-written migrations. `rexctl migrate` (upstream `f1cba64e6`) is an opt-in
  operator tool and is not needed here.

**The model to copy: soundboard, commit `bcfed66b0` in `~/src/fluxer-soundboard`.** It is a new
per-community asset type, and it touches:
- Controller and service: `fluxer_api/src/api/guild/soundboard/{SoundboardController,SoundboardService,SoundboardRepository,SoundboardMappers}.ts`.
- The model `models/GuildSoundboardSound.ts`, and the table (partition `guild_id`, cluster
  `sound_id`).
- Permissions:
  - Creating needs `CREATE_EXPRESSIONS`.
  - Changing someone else's item needs `MANAGE_EXPRESSIONS`, through
    `ContentHelpers.checkModifyExpressionPermission`
    (`guild/services/content/ContentHelpers.ts:20-27`).
  - Two new bits were added, `USE_SOUNDBOARD` and `USE_EXTERNAL_SOUNDS`
    (`packages/constants/src/ChannelConstants.ts:205-207`).
- The limit `max_guild_soundboard_sounds`, through `resolveGuildLimit` and
  `packages/constants/src/LimitConfigMetadata.ts`, with defaults in
  `packages/limits/src/LimitDefaults.ts`.
- S3 upload to the CDN bucket, gateway events `GUILD_SOUNDBOARD_SOUND_*`, and their atoms in
  `fluxer_gateway/src/utils/event_atoms.erl`.
- Guild audit log actions 130-132 (`packages/constants/src/AuditLogActionType.ts:42-44`).
- Cleanup on guild purge (`ExpressionAssetPurger.ts`), and a media-proxy route
  (`fluxer_media_proxy/src/server/asset_path.rs`, `parse_sound_path`).
- Errors in `packages/errors`, and OpenAPI.

**Emoji and stickers.**
- Uploads are base64 data URIs, checked by `decodeValidatedImage`
  (`fluxer_api/src/api/infrastructure/ImageUploadValidation.ts`).
- That function asks the media proxy for metadata, including format, width, height, `animated`, and
  an NSFW verdict. For "blocked" kinds the NSFW mode is `'block'` (L18, L62).
- Per-kind rules live in `packages/constants/src/AssetFormatPolicy.ts`:
  - Emoji: any raster up to 512 KiB, 32-512 px, `animated: 'always'`.
  - Banner: 10 MiB, 480-2400 px, animated only with `feature_animated_banner`.
- Metadata is stripped, and banned hashes are refused (`AvatarService.ts`).
- Emoji are stored at `emojis/{emoji_id}`, **with no guild in the path**
  (`AvatarService.uploadEmoji`).
- `sharp` is already a dependency of the API (`AvatarService.ts:17`).

**Still frame versus animation.**
- The media proxy treats an asset whose hash starts with `a_` as animated by default.
- `?animated=true|false` overrides that (`fluxer_media_proxy/src/server/params.rs:24-32, 91-96`).
- The client builds the still URL as `{hash without a_}.webp?size=N` and the animated URL as
  `{a_hash}.webp?size=N&animated=true`. These are two cache keys (`crates/fluxer-core/src/media_urls.rs:248, 311-332`).

**External emoji authorisation.** There is **none on the media host.**
- Public asset paths (avatars, icons, banners, emojis, stickers, sounds) are served to anyone who
  has the URL (`routes/dispatch.rs:39-95`). The only check is an Origin check for browsers.
- Only attachments are signed.
- Using external emoji is checked when the message is sent: `feature_global_expressions` plus
  `USE_EXTERNAL_EMOJIS` (`fluxer_api/src/api/utils/EmojiUtils.ts:53-64`).
- External soundboard sounds are checked when played: `USE_EXTERNAL_SOUNDS` plus membership of the
  source guild (`SoundboardSendService.ts:121-129`).

**Member object.**
- The schema is `packages/schema/src/domains/guild/GuildMemberSchemas.ts:14-38`. It already carries
  per-guild `avatar`, `banner` and `accent_color`.
- It is built by `mapMemberFields` (`fluxer_api/src/api/guild/GuildModel.ts:125-142`). The
  per-guild avatar and banner are nulled when `is_premium_sanitized`, which is tied to the user
  limit `feature_per_guild_profiles` (defaults 0 restricted, 1 stock: `LimitDefaults.ts:56,105`).
- The gateway keeps member maps and passes unknown keys through. It only normalises `user`, `roles`
  and a few integers (`fluxer_gateway/src/guild/guild_data_normalize.erl:21-30`).
- Member-list items are `#{<<"member">> => Member + presence}`
  (`guild_member_list_read.erl:468-473`).
- Updates go out as `GUILD_MEMBER_UPDATE` from `GuildMemberEventService.ts:30-45`.
- **So a new member field flows into READY, the member list, ADD and UPDATE without gateway
  code.**
- Table columns: `GUILD_MEMBER_COLUMNS` (`database/types/GuildTypes.ts:122-144`). A user's guilds:
  `GuildMembersByUserId` / `userRepository.getUserGuildIds`.

**Instance admin.**
- There is an admin API under `/admin/*`, guarded by `requireAdminACL(AdminACLs.X)`
  (`fluxer_api/src/api/middleware/AdminMiddleware.ts`). It accepts a normal **session** token from a
  user with `admin:authenticate`, the admin OAuth2 bearer, or an admin API key.
- Writes are recorded by `recordAdminWrite`.
- The web panel is `fluxer_admin`, a Rust server-rendered app (`fluxer_admin/src/routes/*`,
  `templates/pages/*`).
- The closest precedent is **custom badges** (upstream `d0c7a51e9`):
  - `BadgeAdminController.ts` and `AdminBadgeService.ts` upload instance-owned images through
    `EntityAssetService.prepareAssetUpload`.
  - They are stored in `InstanceConfigRepository` and published in `/.well-known/fluxer`.
  - The panel page is `fluxer_admin/src/routes/badges.rs` and `templates/pages/badges.rs`.
- `ASSET_PURGE` already lets the admin delete a guild's emoji and stickers
  (`AssetAdminController.ts`).

**Capability advertisement.**
- `/.well-known/fluxer` `features` is built in `fluxer_api/src/api/instance/InstanceController.ts`
  around L103-139. The fork added `presence_activities: true` at L139.
- READY carries `gateway_features` (`fluxer_gateway/src/session/session_ready_dispatch.erl:154-160`,
  commit `b41d06230`).

**Web client.**
- `GuildMember` copies known fields only (`fluxer_app/src/features/member/models/GuildMember.ts`).
- Events are dispatched through a registry (`gateway/events/EventRouter.ts:126-130`).
- So unknown fields and events are ignored, and the web client keeps working untouched.

**Fonts.** The server has no font handling at all (no font MIME type, no parser). `fluxer_admin` only
embeds its own UI fonts.

**Deploy** (see `~/projects/fluxer/README.md`).
- Fork CI (`.forgejo/workflows/build-images.yaml`) builds api (also used for the worker), gateway,
  media-proxy and app-proxy-self-hosted into `registry.forked.io/charles/fluxer-*`.
- Every other image, **including `fluxer-admin`**, is upstream `ghcr.io/fluxerapp/*:v1` pinned by
  digest (`k8s/50-core.yaml:307`).
- Rollout: `scripts/pin-images.sh <tag>`, then apply, then `scripts/upgrade.sh`.

### 3.2 Flaxative

**Member row.** `crates/fluxer-ui/src/screens/main/member_list.rs`.
- Avatar 32 px, padding 4/8, gap 10, name 16 px on a 20 px line with `FONT_SANS_MEDIUM`. The row is
  about 40 px tall.
- An optional second line holds the custom status or "Playing …". There is an owner crown.
- Offline members are dimmed: opacity 0.3 is applied to the name, line, crown and avatar.
- The name is always `text_chat`; there are no role colours.
- Only the **avatar** is hover-tracked (`Hovered::Member`, L212-220).
- The list is **not virtualised**. All rows go into one `Column` (L77-91), and every avatar is
  requested (`media.rs` ~L425). The core subscribes up to 1,000 rows
  (`crates/fluxer-core/src/member_list.rs:24-27`).
- The list is 264 px wide (`theme/tokens.rs:674`).
- #1413 turns a playing member's row into three lines.

**Animation.**
- `crates/fluxer-ui/src/screens/main/media.rs` holds `Hovered` (L50), `is_hovered` (L170),
  `hover_since` (L88), `Animate` (L209), `wanted()` (L347) and the motion helpers (L275-335):
  `reduced_motion`, `gif_auto_play`, and `playback_allowed` (focus).
- Avatars animate on hover only. There is no separate "animate on hover" setting.

**Images.**
- `crates/fluxer-ui/src/images.rs` has a 96 MiB decoded budget; on-screen images are never evicted.
- `crates/fluxer-platform/src/images.rs` has a 64 MiB memory LRU and a 256 MiB disk cache keyed by
  URL. It decodes WebP, GIF and APNG with `image` 0.25. A limit of 48 MiB or 1,000 frames keeps only
  the first frame.
- `member_banner()` already exists (`media_urls.rs:413-426`).

**Fonts.** `crates/fluxer-ui/src/theme/fonts.rs`.
- Twelve IBM Plex TTFs, renamed "Fluxer Sans" and "Fluxer Mono", are embedded and registered at
  startup (`app.rs:356-358`). They were converted from WOFF2 because **fontdb cannot read WOFF2**.
- **Nothing loads a font at runtime today.**
- Stack (Cargo.lock): iced 0.14, cosmic-text 0.15, fontdb 0.23, ttf-parser 0.25.1, swash 0.2,
  skrifa 0.37/0.44, harfrust 0.3, rustybuzz 0.20. All are pure Rust.
- Glyph fallback to other loaded fonts works for monochrome glyphs. Emoji are drawn as Twemoji
  images (`widgets/emoji_text.rs:13-18`).

**Community administration.**
- "Server administration" in Flaxative means **community** admin, not instance admin:
  `crates/fluxer-core/src/admin/*`, `crates/fluxer-ui/src/screens/entity_settings/guild/*` and
  `apps/fluxer/src/admin_rt.rs`.
- Sudo uses `X-Fluxer-Sudo-Mode-JWT`, kept in memory (`screens/main/modals/sudo.rs`).
- The tabs are Overview, Roles, Moderation, Members, Invites and Bans
  (`crates/fluxer-core/src/admin/guild.rs:135-142`).
- **There is no emoji or sticker tab, and no instance-admin page.**
- The upload pattern to copy is the soundboard's:
  - `screens/main/soundboard/upload.rs`: system dialog, file read by the shell.
  - `crates/fluxer-api/src/soundboard.rs:60-75`: data URI in JSON.
  - Permissions in `crates/fluxer-core/src/voice/soundboard.rs:1715-1741`.
- Image data URIs: `apps/fluxer/src/admin_rt.rs` (`image_data_uri`).

**Profile.**
- `crates/fluxer-ui/src/screens/settings/profile.rs` edits the global profile.
- "Edit community profile" is listed as left out (`crates/fluxer-core/src/menus/guild.rs:5-7`).

**Capability probe.**
- `Session::soundboard: SoundboardSupport {Unknown, Supported, Unsupported}`
  (`crates/fluxer-core/src/session.rs:115-185`).
- It reads `features.soundboard` from discovery at READY (session.rs:508). Otherwise it probes once
  with `GET /soundboard-default-sounds`: a 200 means supported; a 404 with `NOT_FOUND` means
  unsupported (L473-482, L614-620).
- The answer is cached per instance origin.
- One `Session` per app today; multi-instance work is pending.

**Protocol.**
- `GuildMember` is `crates/fluxer-proto/src/models/guild.rs:184-218` and `UserPartial` is
  `models/user.rs:27-56`.
- There is **no `deny_unknown_fields`**, so older builds ignore new fields.
- The member list is parsed in `gateway/member_list.rs:123,260`, ADD and UPDATE in
  `gateway/events.rs:384-398`, and READY in `gateway/ready.rs:106-123`.

**Media host allow-list.**
- `MediaHttp::allows` (`crates/fluxer-platform/src/media_source.rs:166-181`) follows
  `endpoints.media` and `static_cdn` (`apps/fluxer/src/runtime.rs:2073-2090`).
- It is called **only** for video (L287). The image cache does not call it. This design requires it
  for banners and fonts (§7).

## 4. Approaches considered

**(1) Full server feature.** A catalogue table, endpoints, member fields and gateway events.
- Pros:
  - Meets every binding decision, including G4 (community uploads, worn anywhere), admin pages, and
    "no client update" for banners.
  - Member payloads are self-contained, so no catalogue lookup is needed to draw.
- Cons:
  - Largest server change, about soundboard-sized minus the web UI.
  - Needs a fork image rebuild, and an admin image build if the panel gets pages.

**(2) Reuse per-community profile banner uploads plus a static catalogue.** Use the existing member
`banner` hash (`guilds/{g}/users/{u}/banners/…`) and give users a gallery of images to upload as
their community banner. This was #1414's route.
- Pros: almost no server work. The field already flows everywhere.
- Cons:
  - It conflates the profile banner (popout header, 480-2400 px) with the row banner, which has a
    different shape, size and fade.
  - It is gated by `feature_per_guild_profiles`.
  - Each user stores their own copy, so it grows storage per wearer and nothing is shared or
    cached.
  - There is no admin catalogue, so G3 and G4 fail.
  - There is no font.
  - The web client would show these images as profile banners.
- **Rejected.**

**(3) Client-bundled set with server-stored ids.** Ship banner and font files in Flaxative, and have
the server store only `nameplate_id` / `font_id` strings.
- Pros: tiny server change, no untrusted files in the client, fully deterministic.
- Cons:
  - Every new banner needs a client release. That violates G2 **[Charles]**.
  - There are no community uploads (G3 and G4 fail).
  - Clients on different versions disagree.
- **Rejected for banners.** It remains a reasonable *fallback for fonts only* (see §5.10 and
  question Q3).

**Recommended: (1)**, with these choices:
- Instance-only, admin-curated fonts loaded at runtime under strict format rules.
- A member payload that names only the banner, so other communities are never revealed.

## 5. The design

### 5.1 Data model (Cassandra, added to `cassandra_target_schema.json`)

Ids are snowflakes from `ISnowflakeService`. `guild_id = 0` means "instance". **[our call]**

```
guild_nameplates            PRIMARY KEY ((guild_id), nameplate_id)
  guild_id bigint, nameplate_id bigint, name text, hash text, animated boolean,
  size_bytes int, creator_id bigint, created_at timestamp, available boolean, version int

guild_nameplates_by_id      PRIMARY KEY ((nameplate_id))          -- wear checks, deletes
  nameplate_id bigint, guild_id bigint, hash text, animated boolean, available boolean

nameplate_wearers           PRIMARY KEY ((nameplate_id), guild_id, user_id)  -- cleanup, "worn by N"
  nameplate_id bigint, guild_id bigint, user_id bigint

font_wearers                PRIMARY KEY ((font_id), guild_id, user_id)       -- font cleanup
  font_id bigint, guild_id bigint, user_id bigint

cosmetic_fonts              PRIMARY KEY ((scope), font_id)        -- scope = 0 (instance)
  scope bigint, font_id bigint, display_name text, family text, hash text, format text,
  size_bytes int, licence text, licence_url text, attribution text, created_at timestamp,
  available boolean, version int

guild_members  (new columns)
  nameplate_id bigint, nameplate_hash text, nameplate_source_guild_id bigint,
  name_font_id bigint, name_font_hash text

guilds  (new columns)
  nameplate_blocklist set<bigint>        -- external banners this community refuses
```

Why this shape:
- The member row stores the banner's hash and source **denormalised**, so building a member response
  needs no extra read.
- To keep the denormalised hash correct, a banner's image is **immutable**. Replacing the image means
  making a new banner; PATCH only renames it. **[our call]**
- `nameplate_wearers` lets deletion, leaving and blocking find wearers without scanning members.

Instance banners use `guild_nameplates` partition 0, not `InstanceConfigRepository` as badges do.
That way one wear check and one media path cover both tiers. **[our call]**

**Limits.** These are new `LimitKey`s in `LimitConfigMetadata.ts` and `LimitDefaults.ts`, editable on
the admin panel's limit page:

| Key | Scope | Default | Meaning |
|---|---|---|---|
| `max_guild_nameplates` | guild | 20 | banners a community may own **[our call; Q4]** |
| `nameplate_upload_max_size` | guild | 4 MiB | upload before re-encode |
| `feature_member_cosmetics` | user | 1 stock, 1 restricted | lets an instance switch wearing off per tier |

These are constants, not limits:
- `MAX_INSTANCE_NAMEPLATES = 200`.
- `MAX_INSTANCE_FONTS = 24`.
- `FONT_MAX_BYTES = 1 MiB`.
- `NAMEPLATE_STORED_MAX_BYTES = 1.5 MiB`.
- `MAX_NAMEPLATE_BLOCKLIST = 200`.
- `NAMEPLATE_NAME` 2-32 characters, like a sound name.

### 5.2 Banner format (validated and normalised by the server)

**Upload**
- A data URI with PNG, JPEG, WebP, GIF or APNG. AVIF, HEIC, JXL and SVG are refused.
- At most `nameplate_upload_max_size`. The source must be at least 320×64.
- Uploads go through `decodeValidatedImage` with a new `AssetKind` `'nameplate'`. Add it to
  `AssetFormatPolicy.ts` and to `EXPLICIT_IMAGERY_BLOCKED_KINDS`, so NSFW images are refused at
  upload.
- Banned hashes and the existing hash scan apply.

**Normalise**
- `sharp(buf, {animated: true})` resizes to **exactly 640×128 (5:1)**, `fit: cover`, centre crop.
  **[our call]**
- Output is WebP: animated WebP if the source animates, otherwise static WebP at quality about 85.
  Metadata is stripped.
- Animated sources are limited to ≤ 8 s and ≤ 150 frames. Anything longer is refused, not
  truncated.
- The stored result must be ≤ 1.5 MiB, otherwise the upload is refused with a "too large after
  conversion" error.
- Why 5:1: the row is about 248×40 at 1x, and 3-line #1413 rows are about 248×64. A cover-fit of
  320×64 (1x) or 640×128 (2x) fills both heights.

**Hash.** `md5[0..8]`, with an `a_` prefix when animated, exactly like avatars.

**Storage key.** `nameplates/{nameplate_id}/{digest}`.

**Public URLs**
- Still: `{media}/nameplates/{nameplate_id}/{hash_without_a_}.webp` (the first frame).
- Animated: `{media}/nameplates/{nameplate_id}/{a_hash}.webp?animated=true`.

**Media proxy change.** Add `"nameplates"` to `parse_standard_asset_path` (`asset_path.rs:26-35`)
with a new `AssetKind::Nameplate`, and allow a snowflake owner key.
- The path contains **no guild id**, so a viewer learns nothing about the source community.
- Like external emoji, the asset is public to anyone who has the URL. **[our call]**

### 5.3 Fonts (instance-only) **[our call, confirmed by analysis; see §6.1]**

**Accepted formats**
- Static TrueType (`0x00010000`, `glyf`) or CFF OpenType (`OTTO`) files, ≤ 1 MiB.
- **WOFF and WOFF2 are refused.** fontdb cannot read them, and decompressing would add Brotli.
- Collections (`ttcf`) are refused.

**Server validation.** This is a new ~200-line sfnt table-directory reader in TypeScript, with no new
dependency.
- Magic number valid; 6 ≤ table count ≤ 48; every table inside the file and not overlapping.
- Required tables are present: `cmap head hhea hmtx maxp name post OS/2`, plus `glyf`+`loca` or
  `CFF `.
- These tables are **absent**:
  - Variable fonts: `fvar gvar avar HVAR VVAR MVAR CFF2 STAT`.
  - Colour and bitmap: `COLR CPAL SVG  sbix CBDT CBLC EBDT EBLC`.
  - Graphite: `Silf Glat Gloc Feat`.
- `numGlyphs` ≤ 20,000.
- The `name` table has a family name (id 16 or 1), printable, ≤ 64 characters. It must not be
  "Fluxer Sans" or "Fluxer Mono", and must not match another instance font's family.
- `OS/2.fsType` must not have the "restricted licence embedding" bit (0x0002) set.
- The file is stored verbatim at `cosmetic-fonts/{font_id}/{hash}.{ttf|otf}` and served raw, like
  sounds. Generalise `parse_sound_path` (`asset_path.rs:108-133`) to a raw-asset allow-list with
  `ttf` and `otf`, content types `font/ttf` and `font/otf`, `nosniff`, and immutable caching.

**Licence metadata.** Required on upload, and shown in the picker and the admin list:
- `licence`, an SPDX id such as `OFL-1.1`.
- `licence_url`.
- `attribution`.

**Where the font applies.** Only the member's name in the member-list row. **[our call; Q6]** It
does not apply in messages, mentions, popouts or autocomplete, so the authoritative name stays in
the normal font everywhere else. This is the main defence against look-alike glyph spoofing.

### 5.4 API

New routes. The OpenAPI document is regenerated (`fluxer_api/src/api/openapi/openapi.json`), and
the client vendors it.

**User and community routes**

| Route | Who | Body / response |
|---|---|---|
| `GET /cosmetics/catalogue` | any user | `{nameplates: Nameplate[] (instance), fonts: Font[], limits: {max_guild_nameplates, upload_max_bytes}}`. Never used as a capability probe (§5.7). |
| `GET /guilds/{g}/nameplates` | member of g | `Nameplate[]` with `user` (creator) and `worn_by` count |
| `POST /guilds/{g}/nameplates` | `CREATE_EXPRESSIONS` | `{name, image: data-uri}` → `Nameplate` |
| `PATCH /guilds/{g}/nameplates/{id}` | creator with `CREATE_EXPRESSIONS`, else `MANAGE_EXPRESSIONS` | `{name}` → `Nameplate` |
| `DELETE /guilds/{g}/nameplates/{id}` | as PATCH | 204; wearers are cleared (§5.6) |
| `PUT /guilds/{g}/members/@me/cosmetics` | member of g | `{nameplate_id?: id\|null, name_font_id?: id\|null}`; an omitted field is unchanged → `GuildMember` |
| `PUT /users/@me/cosmetics/everywhere` | any user | same body → `202 {guild_count}`, applied by a worker job |
| `DELETE /guilds/{g}/members/{u}/cosmetics` | `MANAGE_NICKNAMES` | `{nameplate?: true, name_font?: true}` → 204; moderator reset |
| `GET`/`PUT /guilds/{g}/nameplate-blocklist` | `MANAGE_GUILD` | `{nameplate_ids: id[]}` (≤ 200) |

**Admin routes**

| Route | ACL | Body / response |
|---|---|---|
| `GET`/`POST /admin/cosmetics/nameplates` | `cosmetics:list` / `cosmetics:create` | `{name, image}` → `Nameplate` (guild_id null) |
| `PATCH`/`DELETE /admin/cosmetics/nameplates/{id}` | `cosmetics:update` / `cosmetics:delete` | rename / delete |
| `GET`/`POST /admin/cosmetics/fonts` | `cosmetics:list` / `cosmetics:create` | `{display_name, file: data-uri, licence, licence_url, attribution}` → `Font` |
| `PATCH`/`DELETE /admin/cosmetics/fonts/{id}` | `cosmetics:update` / `cosmetics:delete` | metadata only / delete |
| `GET /admin/guilds/{g}/nameplates` | `asset:purge` | lists a guild's banners |
| `DELETE /admin/guilds/{g}/nameplates/{id}` | `asset:purge` | instance admin removes any community's banner |

The admin routes use the existing `requireAdminACL` and `recordAdminWrite`. They take a session
token from a user with `admin:authenticate`, so Flaxative can call them.

**Shapes**
- `Nameplate`: `{id, guild_id: id|null, name, asset, animated, user?, worn_by?}`.
- `Font`: `{id, display_name, family, asset, format, licence, licence_url, attribution}`.

**Wear check** (PUT `@me/cosmetics` and `everywhere`, done per target guild):
1. The nameplate exists and is `available` (looked up in `guild_nameplates_by_id`).
2. If `guild_id ≠ 0`, the caller is currently a member of the source guild
   (`gatewayService.hasGuildMember`, as `SoundboardSendService.ts:126` does).
3. The id is not in the target guild's `nameplate_blocklist`.
4. The caller's `feature_member_cosmetics` is 1.
5. For a font, the font exists in scope 0 and is available.

**Errors**
- New: `UNKNOWN_NAMEPLATE` (404), `UNKNOWN_COSMETIC_FONT` (404), `MAX_GUILD_NAMEPLATES` (400),
  `NAMEPLATE_BLOCKED_IN_GUILD` (403), `MAX_INSTANCE_FONTS` (400).
- Existing: `MISSING_PERMISSIONS`, `INVALID_IMAGE_FORMAT`, `INVALID_FORM_BODY` for font rule
  failures (with a reason code per rule).
- A non-member asking to wear a community's banner gets `UNKNOWN_NAMEPLATE`, so the response does not
  reveal that the banner exists.

**Rate limits** (new configs in `rate_limit_configs/GuildRateLimitConfig.ts`):
- Uploads: 10 per 10 min per guild.
- `@me/cosmetics`: 10 per 60 s.
- `everywhere`: 2 per 10 min.

**Audit log**
- New guild actions `NAMEPLATE_CREATE`, `NAMEPLATE_UPDATE` and `NAMEPLATE_DELETE`. Take the next free
  numbers after 132 on the fork, and check upstream when rebasing.
- A moderator reset is recorded as `MEMBER_UPDATE` with `changes` on `nameplate_id` and
  `name_font_id`.
- Blocklist edits are recorded as `GUILD_UPDATE`.
- Admin writes go through `recordAdminWrite`.

### 5.5 Gateway

**The member object gains one optional key**, set in `mapMemberFields`:

```
"cosmetics": {
  "nameplate": {"id": "…", "asset": "a_1f2e3d4c"} | null,
  "name_font": {"id": "…", "asset": "9a8b7c6d", "format": "ttf", "family": "Lexend Deca"} | null
}
```

- The key is omitted when both values are null, to keep payloads small.
- **There is no source guild id.** The member row keeps it server-side only.
- `mapMemberFields` nulls the key when the instance turns the feature off.
- This one change reaches READY members, `GUILD_MEMBER_LIST_UPDATE` items, `GUILD_MEMBER_ADD` and
  `GUILD_MEMBER_UPDATE`, because the gateway passes member maps through (§3.1). No Erlang code
  changes for this part.
- A member's own choice changes through the normal `GUILD_MEMBER_UPDATE` in that guild.

**New event: `GUILD_NAMEPLATES_UPDATE`** `{guild_id, nameplates: Nameplate[]}`.
- It goes to the guild, like `GUILD_EMOJIS_UPDATE`, and is sent on create, rename and delete.
- Its atom goes in `event_atoms.erl`, and in session passive handling as the soundboard did
  (`session_passive.erl`).
- Catalogue lists are **not** added to READY. Clients fetch them lazily when a picker or admin tab
  opens.

**The instance catalogue has no event.** **[our call]**
- Changes are rare, and member payloads are self-contained.
- Clients refetch `GET /cosmetics/catalogue` at READY, when a picker opens, and when they meet an
  unknown font id (at most once a minute).

### 5.6 Lifecycle rules (community banners worn elsewhere)

A worker job (`fluxer_api` worker, as the guild purge does) clears choices and dispatches a
`GUILD_MEMBER_UPDATE` per affected membership.

| Event | What happens |
|---|---|
| Wearer **leaves, is kicked or banned** from the source community G | Clear every membership of that user whose `nameplate_source_guild_id = G`. **[our default; Q2]** |
| Banner **deleted** (by its community, or by the instance admin) | Clear every wearer listed in `nameplate_wearers`, then delete the media. |
| Source **community deleted** | Delete all its banners, which clears their wearers as in the row above. Hook into `ExpressionAssetPurger`. |
| Target community **blocks** a banner id | Clear the wearers of that id in that community only. |
| Instance **font deleted** | Clear every wearer of the font, found through `font_wearers` (§5.1). |
| Wearer **leaves the community where they wear it** | Their member row is deleted, so nothing remains. |

**"Set everywhere"**
- Applies any banner the user may wear, instance or community, and/or a font, to **all communities
  the user is currently in**. It uses `getUserGuildIds` and runs the wear check per guild.
- Communities that block the banner are skipped, and the response gives the skipped count.
- A null value removes the choice everywhere.
- ~~Communities joined later do not inherit the choice. **[our call; Q5]**~~ **Amended 2026-12-02
  (#1541, Charles: "Even if the name banners were set to 'all communities', joining a new community
  does not show them"):** the choice is kept server-side as the user's default
  (`user_cosmetics_defaults`) and worn when a membership is made (any join, creating a community),
  each field re-checked there; a later choice in one community is never overwritten. A community
  banner follows only while the user is in its source. The server's design:
  `.forgejo/DESIGN-cosmetics-default.md` on the fork's branch `fix-cosmetics-default`. Communities
  gained two `nameplate_flags` switches with it: bit 1 `HIDE_EXTERNAL_NAMEPLATES` ("Show banners from
  other communities") and bit 4 `NO_WEAR_ELSEWHERE` ("Let members wear this community's banners
  elsewhere"), behind READY's `nameplate_switches_external`.

### 5.7 Capability advertisement and detection

**Server side**
- `features.member_cosmetics: true` in `/.well-known/fluxer` (`InstanceController.ts`, next to
  `presence_activities`).
- `"member_cosmetics"` in READY `gateway_features`.

**Client side** **[Charles, 2026-11-25: "make sure the server emits that capability to the client so
that we don't poke servers that don't have it"]**
- **There is no probe.** Unlike the soundboard, the client never sends a request to find out.
- Add `Session::member_cosmetics: bool`, set like `presence_activities`: from discovery
  (`features.member_cosmetics`), then replaced by every READY (`gateway_features` contains
  `"member_cosmetics"`; a READY without the list says no). `false` after a logout and before discovery.
- An absent key, or `false`, means unsupported.
- While it is `false`, the client sends **no cosmetics request at all** for that session: no catalogue,
  no community banner list, no choice, no blocklist, no admin route. It shows no picker entry, no admin
  tab and no "Edit community profile" cosmetics section.
- Cosmetics fields are still drawn if they appear in member payloads (they cannot appear on a server
  without the feature).
- Per account after multi-instance: the flag lives in that account's `Session`.
- The fork also advertises `features.soundboard: true` (an optional, independent server task), so that
  Flaxative stops probing for the soundboard on the new build. The client's soundboard probe fallback
  stays for older fork builds and upstream.

### 5.8 Pages and pickers

**Server admin panel (`fluxer_admin`).**
- A new "Cosmetics" page, modelled on `routes/badges.rs` and `templates/pages/badges.rs`:
  - two tables, Banners (preview, name, worn-by count, delete) and Fonts (sample text in the font,
    family, licence, delete);
  - upload forms.
- The guild detail page gets a "Banners" tab with delete, under `asset:purge`.
- New ACLs `cosmetics:{list,create,update,delete}` in `packages/constants/src/AdminACLs.ts`.
- **Cost:** the fork must start building the `admin` image. Add it to `build-images.yaml`, and switch
  `k8s/50-core.yaml:307` from ghcr to `registry.forked.io`.

**Flaxative, community settings** (`crates/fluxer-core/src/admin/guild.rs` `GuildTab`).
- A new **"Banners"** tab, visible with `CREATE_EXPRESSIONS` or `MANAGE_EXPRESSIONS`:
  - a grid of previews (stills; animate on hover), with name, creator and worn-by count;
  - upload through the soundboard upload pattern, with a 5:1 crop preview;
  - rename and delete following the permission rules;
  - the count against the limit.
- Under Moderation, a **"Banners from other communities"** list of blocked ids, editable with
  `MANAGE_GUILD`. A member's context menu gets "Block this banner here".
- The member context menu gets **"Reset banner and font"**, with `MANAGE_NICKNAMES`.

**Flaxative, instance admin.**
- There is none today. Add a minimal **"Instance" section** under Settings, shown only when the
  current user has `admin:authenticate`. Read the user's ACLs from `/users/@me` if exposed, or call
  `GET /admin/cosmetics/nameplates` once the capability is advertised (a 403 hides it).
- It has two pages, Banners and Fonts, with the same features as the panel.
- It calls the `/admin/*` routes with the session token, plus sudo where the API requires it.
- **Our default (Q1): build the `fluxer_admin` page first** (smaller and server-only). The Flaxative
  instance section comes later.

**Flaxative, the user's picker.**
- Entry points:
  - The community menu gets **"Edit community profile"**
    (`crates/fluxer-core/src/menus/guild.rs`). It opens a sheet that has, for now, only the
    "Name banner" and "Name font" sections. #1414 part 2 can add avatar, banner, bio and pronouns
    later.
  - Settings → Profile gets a "Name style" card with the same picker and a "Use in all my
    communities" button that calls `everywhere`.
- Banner picker:
  - Sections: "None", "Instance", then one section per community the user is in that has banners,
    like the external emoji picker.
  - Clicking previews immediately on a **live sample row**: the user's avatar and name at real size,
    in both the current theme and the other theme, animated on hover.
  - Buttons: "Save", "Remove", "Use in all communities".
- Font picker:
  - A list rendered in each font with the user's own display name, plus the licence line and
    "Default".
  - A font that failed client validation is listed as unavailable.
- If a community blocks the selected banner, the save error says so.

### 5.9 Member list drawing rules (Flaxative)

**Layout.**
- The banner is drawn **under** the row content, filling the full row rectangle (248 px wide at 1x;
  height = row height). It is cover-scaled from 5:1, **anchored right**, cropped vertically from the
  centre.
- An alpha **fade mask** runs from fully transparent at x = 30 % of the row width to opaque at
  x = 70 %. **[our call]**
  - Implementation: a custom `canvas` or shader quad with a horizontal gradient alpha. iced's `image`
    widget has no mask, so draw a gradient quad in the row background colour over the image, from
    opaque on the left to transparent.

**Legibility.**
- A **scrim** in the row-background colour sits behind the name and the status/game lines. It covers
  the full text width plus 8 px, at 55 % alpha in Dark and 70 % in Light. **[our call]**
- A test checks WCAG contrast ≥ 4.5:1 for `text_chat` over the worst-case blend in each theme,
  using pure white and black banners.
- Name colour, crown, presence dot and controller icon are unchanged and drawn above.

**Hover.**
- Add a **row-level** `mouse_area`: `Hovered::MemberRow(user_id)`.
- While a row is hovered:
  - both the avatar and the banner request their animated URL and play from the first frame
    (`hover_since`);
  - when hover ends, they return to the still image.
- Banners animate **only** on row hover. `gif_auto_play` does not make them autoplay. **[Charles]**
- No animation when `reduced_motion` is on, or when `playback_allowed` is false (unfocused).

**#1413 three-line rows.** The banner fills the taller row with the same cover/anchor rule. The game
block's green timer sits on the scrim. The controller icon and crown stay at the right edge, above
the banner.

**Offline.** The banner is drawn at the same `OFFLINE_OPACITY` (0.3) as the rest of the row.
**[our call]**

**Streamer mode.** Cosmetics are not personal information, and no mask hides them. **[our call]**

**Font.**
- The name is drawn in the member's font family at the same 16 px size and 20 px line, and
  single-line ellipsised exactly like today.
- Glyphs the font lacks fall back to Fluxer Sans and system fonts through cosmic-text.
- If the font is not loaded yet or failed validation, the name is drawn in `FONT_SANS_MEDIUM`.
- After loading, the client measures the advance of "W" at 16 px. If it is < 6 px or the font's
  x-height is < 30 % of its em, the font is treated as unusable and the default font is used.

**Settings.** Add one accessibility toggle, **"Show member name styles"** (banners and fonts), on by
default. **[our call]** Record it in `docs/parity/settings.toml` as Flaxative-only.

### 5.10 Client font handling (trust model)

- **Trust model:** only fonts from the instance admin, fetched from the instance's own media host,
  after both server and client validation.
- **Fetch:** the client downloads `cosmetic-fonts/{id}/{hash}.{ext}` through the image cache's HTTP
  client. The host must pass `MediaHttp::allows`, and the file must be ≤ 1 MiB (stream with a cap).
  It is cached on disk by URL.
- **Validate in the client** on a blocking worker, inside `catch_unwind`, with a 2 s budget:
  - parse with `ttf-parser::Face::parse`;
  - re-check the table rules of §5.3 (no variable, colour or Graphite tables; the family name rules;
    `fsType`);
  - shape a fixed test string plus the user's name with the same cosmic-text path.
  - Any failure means the font is "unavailable for this run".
- **Load** with `iced::font::load(bytes)`. Fonts cannot be unloaded, so:
  - load lazily, only when a visible row uses the font;
  - cap at **12 fonts and 8 MiB per app run**; past that, use the default font;
  - deduplicate by content hash across instances.
- **Family collisions:** select by `family` from the payload. Refuse a font whose family equals a
  bundled family, or a family already loaded with a different hash (possible across instances).
- **Never** apply a server font to anything but the member-list name.

## 6. Security and abuse

### 6.1 Untrusted fonts

**Who parses them.** In the client: fontdb/ttf-parser at load, then swash/skrifa (rasterising) and
harfrust/rustybuzz (shaping) at draw. All are pure Rust; ttf-parser and skrifa are heavily fuzzed and
avoid `unsafe` parsing. So the realistic risks are **panics** (which would crash iced), **pathological
CPU** (deep composite glyphs, GSUB/GPOS lookup storms; the shapers have operation limits) and
**memory** (huge tables). They are not memory corruption as with C FreeType or HarfBuzz.

**Mitigations**
- Only the instance admin can upload fonts.
- Server-side table allow-list and size caps.
- The client pre-flights each font with `catch_unwind` and a time budget before `font::load`.
- Per-run caps on how many fonts load.
- The font is used only for one short string per row.

**Sandboxing.** A subprocess sandbox for font parsing is not justified at this trust level.
**[our call]** A stronger server step, running the OpenType Sanitizer (`ots-sanitize`, as Chrome and
Firefox do) in the API image, is a follow-up option.

**Fonts the client bundles itself.**
- This is Approach 3, used for fonts only.
- It removes untrusted-font parsing entirely. The cost is a client release per new font, which
  Charles only ruled out for **banners**.
- It stays the fallback if the runtime path proves fragile (Q3).

**Licences.** Upload requires a licence id, URL and attribution, and fonts that refuse embedding
(`fsType` 0x0002) are refused. The admin page and the picker show the licence.

### 6.2 Impersonation and legibility

**Impersonation**
- A font can remap glyphs, so "Alice" could render as "Bob". Defences:
  - Fonts are instance-curated.
  - The font is applied only in the member list.
  - Popouts, mentions and messages show the real name in the normal font.
  - Moderators can reset a member's font.
- Banners cannot change the name's text. A banner that imitates a staff badge or another name is
  a moderation case: delete it or block it.

**Legibility**
- The scrim, the contrast test, the minimum-advance check, the fallback font, and the user toggle
  (§5.9).

### 6.3 Moderation across communities

| Who | Can do |
|---|---|
| Instance admin | Delete any instance or community banner and any font (all wearers are cleared). Banned-hash and NSFW blocking apply at upload. |
| Source community (`MANAGE_EXPRESSIONS`, or the creator with `CREATE_EXPRESSIONS`) | Rename or delete its own banners everywhere. |
| Receiving community | **Default:** (a) `MANAGE_NICKNAMES` resets a member's banner and font in this community; (b) `MANAGE_GUILD` blocks specific external banner ids, which clears current wearers here and refuses future wears. **[our call; Q7]** |
| Any user | Report the wearer through the existing user report flow, choosing "profile". No new report type. **[our call]** |

Options considered for the receiving community:
1. No control. Rejected: a community could not keep its member list clean.
2. Per-member reset only.
3. Per-banner blocklist. **This is the default, together with option 2.**
4. A switch "Allow banners from other communities" (on or off).
5. A new permission bit like `USE_EXTERNAL_EMOJIS`.

Why not option 5:
- It is **not nearly free.** The soundboard's `USE_EXTERNAL_SOUNDS` needed:
  - constants and `DEFAULT_PERMISSIONS`;
  - web-client permission labels and i18n;
  - Flaxative permission UI.
- Existing roles do not get new bits automatically.
- Unlike sending an emoji, wearing is a lasting state, so a role change would have to re-check every
  wearer.
- Reusing `USE_EXTERNAL_EMOJIS` would silently change what that bit means.
- So no permission is added. **[our call]**

Option 4 is a cheap addition: one boolean on `guilds` and the same clearing job. It is offered in Q7.

### 6.4 Privacy

- Every URL is on the instance's media host. Images come from the CDN bucket and are served by the
  media proxy.
- Banner paths carry only the banner id. Member payloads never name the source community. A viewer
  who is not a member learns only that the image exists.
- The Flaxative image cache must start enforcing `MediaHttp::allows` for banner and font URLs. Today
  only video does (§3.2).
- `worn_by` counts are shown only to the source community's members and to admins.

## 7. Performance budget

**Server**
- No extra read per member response, because fields are denormalised.
- Per-guild catalogues are read only on request.
- The clearing jobs are batched at about 100 memberships per batch.
- "Everywhere" touches at most the user's guild count (≤ 200 on stock limits) and is rate-limited.

**Payload.** About 90 bytes per member wearing cosmetics. Nothing is added when unset.

**Client images**
- Still banners are 640×128 WebP, typically 10-40 KB, about 320 KB decoded each.
- **Many members share an instance banner**, and the URL cache key deduplicates them.
- Request only rows within the viewport ± one screen. This needs scroll-offset tracking on the
  member list's `scrollable` (a prerequisite task; today all rows are requested).
- Decode at display size: 1x → 320×64 = 80 KB, 2x → 320 KB.
- Budget: **≤ 40 distinct still banners decoded (≤ 13 MB at 2x)**, inside the 96 MiB UI budget.
- Animation: only the hovered row. Worst case 150 × 640×128×4 = 49 MB. That is just over
  `MAX_ANIMATION_BYTES` (48 MiB), so decode animations at **1x height when the scale factor is 1**.
  Either way, the 150-frame server cap and the 48 MiB client cap bound it. One animation at a time.

**Fonts.** ≤ 12 loaded per run, ≤ 8 MiB in total. Shaping cost matches today's (one 16 px line per
row).

**Frame rate.** The banner is one textured quad plus one gradient quad per visible row. Hover
animation ticks only while hovered, through `State::playing`.

## 8. Compatibility

- **Upstream or other servers:**
  - no capability, so no UI;
  - payloads have no `cosmetics`, so nothing is drawn.
- **Original web client:**
  - it ignores the `cosmetics` key and `GUILD_NAMEPLATES_UPDATE` (registry dispatch);
  - nothing is shown and nothing breaks;
  - the soundboard showed the web client can be extended later if wanted.
- **Older Flaxative:**
  - no `deny_unknown_fields`, so the field is ignored;
  - plain rows.
- **Multi-instance:** capability, catalogue, font cache and loaded-font registry are keyed by
  (account, instance origin). Fonts are deduplicated by content hash. Choices are per account per
  community, as member rows already are.
- **Fork rebases:**
  - new tables and columns are additive;
  - audit action numbers and permission-free design minimise conflicts;
  - re-check that the audit numbers are unused on each upstream sync.

## 9. Rollout

**Order**
1. Server API, media proxy and gateway atoms: one fork PR, with tests.
2. `fluxer_admin` "Cosmetics" page: a second PR, plus a CI change to build the admin image.
3. Deploy (below).
4. Client, which starts **after the multi-instance work lands** **[our call]**:
   1. proto types, fixtures, the `member_cosmetics` capability flag;
   2. member-list viewport tracking plus row hover;
   3. banner drawing;
   4. font loader;
   5. picker and "Edit community profile";
   6. community Banners tab and moderation actions;
   7. later, the instance section.

   Each step gets its own issue under a new milestone. Interfaces land first, as CLAUDE.md requires.

**Each half can be tested alone**
- Server: vitest-style service and route tests, like `guild/soundboard/tests/*.test.ts`, plus
  media-proxy Rust tests like `dispatch.rs:898-934`.
- Client: everything runs against `cargo run -p fluxer -- --devserver` with new recorded fixtures:
  - a READY and a member list with `cosmetics`;
  - a catalogue;
  - `GUILD_NAMEPLATES_UPDATE`;
  - a small OFL test font and a banner WebP checked into the fixtures.

  No live server is needed.

**Deploy on Charles's k8s**
1. Merge the fork PRs to `main`. CI builds api, gateway, media-proxy, app-proxy (and admin, once
   added) as `…-sb.<sha>`.
2. Run `scripts/pin-images.sh <tag>`. If admin is now fork-built, edit
   `k8s/50-core.yaml:307` / `pin-images.sh` to pull it from `registry.forked.io`.
3. Apply, then `scripts/upgrade.sh`.
4. The API applies the new tables and columns at startup. This needs the Cassandra login to have
   CREATE and ALTER, which it already has: the soundboard table was created this way.
5. No secrets change. Check that the defaults of the new limit keys appear on the admin limit page.
6. Rollback is the previous image tag. The extra columns are harmless.

## 10. Testing

**Server**
- Upload validation per format: animated and static, oversize, NSFW refused, 5:1 output exactly
  640×128, frame and duration caps.
- Font validator: one fixture per forbidden table, WOFF2 refused, `fsType`, family collision,
  truncated or overlapping tables.
- Permissions:
  - `CREATE_EXPRESSIONS` creates; the creator edits; `MANAGE_EXPRESSIONS` edits others' banners.
  - Wearing needs source membership, otherwise `UNKNOWN_NAMEPLATE`.
  - A blocklisted banner gets 403.
  - Moderator reset needs `MANAGE_NICKNAMES`.
- Lifecycle jobs: leave, delete banner, delete guild, block, delete font. Each clears exactly the
  right rows and dispatches `GUILD_MEMBER_UPDATE`.
- "Everywhere": skipped and blocked counts, rate limit.
- `mapMemberFields`: no `cosmetics` key when unset, and no source guild id ever.
- Audit entries. Discovery and READY flags.
- Media proxy: `nameplates/{id}/…` still and animated; fonts served raw with the right content type;
  bad owner or extension gives 404.

**Client**
- Unit tests: proto parsing, with and without `cosmetics` and with garbage values (lenient);
  the capability flag (discovery and READY; zero cosmetics requests to a server without it); wear-option list building; font validator on bad fixtures (no
  panic); font caps.
- Screenshot goldens in Dark and Light:
  - plain row (unchanged);
  - banner row;
  - offline banner row;
  - 3-line #1413 row with banner;
  - custom font;
  - font with missing glyphs (fallback);
  - hover frame;
  - picker;
  - community Banners tab.
- Contrast test (§5.9).
- Performance check: a devserver fixture with 1,000 members, 200 of them with distinct banners.
  Assert the number of decoded images stays within budget while scrolling.

## 11. Open questions for Charles (most important first; each has a default so the build is not blocked)

1. **Where does the instance admin manage banners and fonts first?** Default: the server's admin
   panel (`fluxer_admin`), which means the fork must start building the admin image. A Flaxative
   "Instance" section comes later. Flaxative has no instance-admin pages today.
2. **What happens to a community banner when the wearer leaves that community** (given Charles's
   rule that community banners are worn everywhere)? Default: it is removed from every community
   where they wear it, because they no longer "may wear it". Alternative: keep it until they change
   it, like an external emoji in an old message.
3. **Fonts: runtime-loaded from the server (this design) or a fixed set bundled in Flaxative?**
   Default: server-hosted, instance-only, static TTF/OTF only, validated on both sides. Bundling is
   safer, but each new font needs a client release. Your "no client update" rule was about banners.
4. **Limits.** Default: 20 banners per community (emoji allow 500, sounds 200), 4 MiB upload,
   1.5 MiB stored, 8 s and 150 frames for animations, 200 instance banners, 24 fonts of ≤ 1 MiB.
5. **"Set everywhere": also for communities joined later?** Default: no. It applies to your current
   communities only. A "default for new communities" setting can come later.
6. **Where else does the name font show?** Default: the member list only. Messages, mentions and
   popouts keep the normal font, to limit look-alike spoofing.
7. **What can a community do about banners from elsewhere?** Default: moderators reset a member's
   banner and font (`MANAGE_NICKNAMES`), and admins block specific banner ids (`MANAGE_GUILD`). No
   new permission bit is added: unlike `USE_EXTERNAL_EMOJIS` it is not cheap here, and existing
   roles would not get it. A cheap extra is a switch "Allow banners from other communities".
8. **Who may upload community banners?** Default: `CREATE_EXPRESSIONS`, the same as emoji and sounds.
   Alternative: `MANAGE_EXPRESSIONS` only.
9. **Should anyone see where a banner comes from?** Default: no. Only the wearer (in the picker) and
   admins see the source community.
10. **Crop.** Default: centre crop to 5:1, with a preview at upload.
11. **Look.** Default: fade from 30 % to 70 % of the row width; banner dimmed with offline members;
    shown in streamer mode.
12. **User toggle "Show member name styles".** Default: on.

## 12. Out of scope

- Tags (the community tag badge); parked.
- A "New Player" badge.
- The web client UI.
- Cosmetics anywhere except the member-list row: messages, popouts, voice tiles, DMs.
- Per-community avatar, banner, bio and pronouns editing (#1414 part 2), apart from the new "Edit
  community profile" entry, which hosts this picker.
- Fonts uploaded by communities.
- Paid gating.
- The OTS sanitiser.
- A windowed or virtualised member list beyond the viewport-limited image requests needed here.
