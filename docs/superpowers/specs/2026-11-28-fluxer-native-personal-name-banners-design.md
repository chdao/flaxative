# Personal name banners — design

Date: 2026-11-28. Status: **Approved by Charles on 2026-11-28 ("Go"), with the three recommended
defaults (§11). Tracking issue #1516.** Plans: `docs/superpowers/plans/2026-11-28-personal-name-banners-server.md`
and `…-client.md`; where the plans needed a change, the section says "Amended 2026-11-28 (plans)". It builds on sub-project 21, "Member cosmetics"
(spec `2026-11-25-fluxer-native-member-cosmetics-design.md`, called "the cosmetics spec" below; plan
`docs/superpowers/plans/2026-11-25-fluxer-native-member-cosmetics.md`). It also settles how follow-up
#1494 ("Allow banners from other communities") fits the new community setting. It covers both halves:
the server fork (`git.forked.io/charles/fluxer`) and Flaxative (`charles/fluxer-native`).

Decisions are marked like this:
- **[Charles]**: Charles decided it, and it is binding.
- **[orchestrator]**: the orchestrating session chose it on 2026-11-28. Charles may overrule it.
- **[our call]**: this design chose it. Charles may overrule it.

Paths:
- Server paths are relative to the fork's `origin/main` at `b9d1907e4`, which is member cosmetics
  plus game icons.
- Client paths are relative to `origin/settings` of `~/src/fluxer-native` at `257d7f2e7`.

---

## 0. Decided

Charles, 2026-11-28:

> "each user can upload its own name style banner? kind of like the profile banner?"

This is the feature: a member-list name banner that the **user** owns. It sits on top of the
instance banners and the per-community banners of sub-project 21. **[Charles]**

> "One per user is right."

> "Yes, communities should have a setting to decide if they display personal banners."

Orchestrator's calls **[orchestrator]**:
- **Count.** An instance limit key, editable on the admin page like the existing cosmetics limits.
  The default is 1. A value of 0 turns the feature off for the users it applies to.
- **Animation.** Allowed, under the same validation as today's banners: 5:1, normalised to 640×128,
  at most 8 s and 150 frames, and the same byte caps.
- **Fonts.** Name fonts stay admin-uploaded only. This was Charles's earlier decision.
- **Where it can be worn.** In every community that displays personal banners, and through "Use in
  all communities".
- **Moderation.** The existing per-community reset and block of a member's name style keep working,
  and they cover personal banners. An instance admin can remove any user's personal banner.
- **Replace.** Replacing the upload changes what the user wears everywhere, at once.
- **Delete.** Deleting the upload takes it off everywhere.

## 1. Intent

Today a member can choose from two kinds of banner (cosmetics spec §5):
- an instance banner, curated by the admin;
- a banner uploaded by a community the member belongs to.

A personal banner adds a third source: a picture the user uploads for themselves, as they upload a
profile banner. Only that user can wear it. The user wears it per community, or in all communities at
once. Each community decides whether its member list displays personal banners.

The risk is plain: **any member can now put a picture of their own choice into every member list
they appear in.** The design therefore spends as much on controls and on honest cache semantics
(§6) as on the upload itself.

## 2. Goals, non-goals

**Goals**
- G1: Each user may upload `max_personal_nameplates` personal banners. The default is 1.
  **[Charles, orchestrator]**
- G2: A personal banner is drawn exactly like any other banner. Today's Flaxative builds draw it
  **without a client update** (§5.5).
- G3: A community setting decides whether that community displays personal banners. **The server
  enforces it**, so every client honours it, old or new. **[Charles]**
- G4: Replacing or deleting the upload takes effect everywhere the user wears it. **[orchestrator]**
- G5: Every existing control also works on personal banners, from old clients too: moderator reset,
  block by id, instance removal, and limit 0.
- G6: Servers without the feature, upstream, the web app and older Flaxative builds keep working.

**Non-goals**
- Personal name fonts. Fonts stay instance-only. **[Charles, earlier]**
- A free-form crop. The upload is centre-cropped to 5:1, as community banners are, with a preview.
  There is no pan or zoom (§8.2).
- A new report type (§6.3).
- Showing personal banners anywhere but the member-list row: not in messages, popouts, voice tiles
  or DMs. The cosmetics spec §12 applies unchanged.
- A web-app UI.
- Gating by premium, or by `feature_animated_banner`. That key is the profile banner's gate; this
  feature's gate is the new count key.

## 3. What exists today (what this builds on)

### 3.1 Server fork

**The banner pipeline**
- `fluxer_api/src/api/cosmetics/NameplateImageService.ts`:
  - `prepare(dataUri, maxUploadBytes)` runs `decodeValidatedImage` with kind `'nameplate'`. The
    media proxy's NSFW verdict, under mode `'block'`, is used *if an NSFW endpoint is configured*
    (`fluxer_media_proxy/src/nsfw.rs`, `NSFWPolicy`). It also checks banned avatar hashes and the
    sha256 file blocklist (`contentModerationService.scanFileBuffer`, surface `'nameplate'`).
  - It checks the header-only pixel caps, refuses animated APNG, and enforces the frame and duration
    caps.
  - It runs a sharp cover-resize to 640×128 WebP and enforces the stored-size cap
    (`NAMEPLATE_STORED_MAX_BYTES`, 1.5 MiB).
  - At most 2 encodes run at once per process; a long queue answers 503 with `Retry-After`.
- The hash is `md5[0..8]`, with an `a_` prefix when animated. The storage key is
  `nameplates/{id}/{digest}`.
- `upload()` and `deleteMedia()` write the CDN bucket directly. They do not use the asset deletion
  queue.

**Tables** (`database/types/CosmeticsTypes.ts`, `NameplateRepository.ts`)
- `guild_nameplates ((guild_id), nameplate_id)`, where `guild_id = 0` (`INSTANCE_SCOPE`) is the
  instance catalogue.
- `guild_nameplates_by_id ((nameplate_id))`, with `guild_id, hash, animated, available`. It serves
  wear checks and deletes.
- `nameplate_wearers ((nameplate_id), guild_id, user_id)`. The clearing jobs walk it with a cursor.
- `guild_members` stores `nameplate_id, nameplate_hash, nameplate_source_guild_id` **denormalised**.
  For that reason a community banner's image is immutable.
- `guilds.nameplate_blocklist set<bigint>`.

**Wearing** (`WearCheck.ts`, `CosmeticsService.ts`)
- `PUT /guilds/{g}/members/@me/cosmetics` runs these steps:
  1. The banner exists and is available.
  2. For a community banner, the caller is currently a member of its community.
  3. The target community does not block it.
  4. `feature_member_cosmetics` is 1.
  5. The font exists.
- `PUT /users/@me/cosmetics/everywhere` answers 202 with `{guild_count, skipped_count}`. A worker job
  then rechecks each community and writes it.
- Saving and "everywhere" are limited by the instance limit keys `member_cosmetics_saves_per_minute`
  (default 10) and `member_cosmetics_everywhere_per_minute` (default 3). A key at 0 answers
  `MISSING_PERMISSIONS`.
- Member writes take the member write lock (`writeLocked`). They add the wearer index row before the
  member write and remove it after.

**Clearing** (`CosmeticsCleanup.ts`, worker task `clearNameplateWearers`)
- The job kinds are `source_left`, `nameplate_deleted`, `blocked` and `font_deleted`.
- `clearWornCosmetics` re-reads the member under the lock and clears only what still matches.
  `finishNameplateDeletion` deletes the media, then the rows.

**What viewers receive** (`MemberCosmeticsView.ts`, `guild/GuildModel.ts mapMemberFields`)
- The member object's optional key is
  `cosmetics: {nameplate: {id, asset} | null, name_font: {...} | null}`.
- The banner part is built from the member row's denormalised hash, with **no read**. The font part
  is checked against a 10 s per-process cache of font rows (`FONT_CACHE_TTL_MS`).
- The user is read in a batch, but only when a limit rule could turn `feature_member_cosmetics`
  off.
- The gateway keeps member maps and passes unknown keys through. A change reaches viewers only
  through a `GUILD_MEMBER_UPDATE` dispatched by the API.

**Moderation**
- `DELETE /guilds/{g}/members/{u}/cosmetics {nameplate?, name_font?}` needs `MANAGE_NICKNAMES` and
  a higher role. It is audited as `MEMBER_UPDATE`.
- `GET`/`PUT /guilds/{g}/nameplate-blocklist` needs `MANAGE_GUILD`. Its ids are not checked, so it
  reveals nothing. It is audited as `GUILD_UPDATE`.

**Capability**
- `features.member_cosmetics` in `/.well-known/fluxer` (`InstanceController.ts`).
- `member_cosmetics` in READY `gateway_features`. It is absent when the limits turn
  `feature_member_cosmetics` off for everyone (`featureAvailableToSomeone`).

**Profile banner** (the parallel Charles drew)
- It is uploaded through `PATCH /users/@me {banner}` (`UserAccountProfileService.processBannerUpdate`),
  then `EntityAssetService.prepareAssetUpload`, and stored as `users.banner_hash` at
  `banners/{user_id}/{hash}`.
- It is 480-2400 px, and animated only with `feature_animated_banner`.
- It is limited to 25 changes per 30 minutes per user (`banner_change:{user}`). Old hashes go through
  the asset deletion queue (`IAssetDeletionQueue`, worker `ProcessAssetDeletionQueue`, optional CDN
  purge).

**Instance admin**
- `AdminUserProfileService.clearUserFields` (ACL `user:update:profile`) clears avatar, banner and
  other profile fields. It can do so under an enforcement basis, and it is audited as `clear_fields`.
- Limit rules match users by **traits** (`LimitFilter.traits`), and `user:update:traits` sets them.
  So "this one user may not upload" is already possible: a rule that sets the key to 0 for a trait.

**Media.** The media proxy serves `nameplates/{snowflake}/{hash}.webp`, with `?animated=true` for an
animated banner. The response carries `Cache-Control: public, max-age=31536000` (`http_headers.rs`).
The proxy keeps a TTL-bounded in-memory byte cache (`byte_cache.rs`).

**Guild objects.** `guild_data_normalize.erl` normalises a fixed list of integer fields and passes
other keys through. A new guild field therefore reaches READY and `GUILD_UPDATE` once the API emits
it.

### 3.2 Flaxative

- **Store.** `crates/fluxer-core/src/cosmetics/` holds the catalogue, the community lists, the
  actions and outcomes (`PickerOutcome`, `CosmeticsError`, `EverywhereResult`), the blocklists and
  the permissions. `ApiRequest::is_cosmetics()` (`effect.rs:1163`) gates every cosmetics request on
  `Session::member_cosmetics`.
- **Picker.** `crates/fluxer-ui/src/screens/main/cosmetics_picker.rs` is shared by "Edit community
  profile" (`modals/community_profile.rs`) and Settings → Profile's "Name style" card
  (`screens/settings/profile.rs`). It shows sample rows in both themes, then the "Name banner"
  tiles (None, Instance, one section per community), then "Name font". Its buttons are Save, Remove
  and "Use in all communities".
- **Upload with crop preview.** The community Banners tab
  (`screens/entity_settings/guild/banners.rs`) has the system file dialog, `centre_crop` (a 5:1
  preview cut from the middle) and `UserAction::UploadNameplate`, sent as a `data:` URI. The profile
  banner has **no** crop (`settings/profile.rs`: "Change banner" / "Remove banner").
- **Drawing.** `widgets/nameplate.rs` and `member_list.rs` draw a banner from
  `MemberCosmetics.nameplate: NameplateRef {id, asset}` through `media_urls::nameplate_image`
  (`nameplates/{id}/{hash}.webp?size=…`). It is still, and animates on row hover. Restricted loads
  go through `ImageLoader::load_restricted` (media-host allow-list).
- **Moderation UI.** Community settings → Moderation has "Banners from other communities" (the
  blocklist, with `MANAGE_GUILD`). The member menu has "Block this banner here" and "Reset banner and
  font" (`menus/cosmetics.rs`).
- **Fakes.** `crates/fluxer-devserver/src/cosmetics.rs` and `images.rs` (`nameplate_frames`) provide
  them.

## 4. Approaches

**(A) User-owned nameplate rows, reusing the nameplate pipeline.**
- A personal banner is a nameplate row with a user owner, in a new per-user table. It goes through
  the same `NameplateImageService` and the same `nameplates/{id}/…` media path.
- It is worn through the same member cosmetics routes, with one new member column.
- Pros:
  - Validation, NSFW, the hash scheme, the media route, the wearer index, the clearing jobs, the
    blocklist and the payload shape are all reused.
  - **No media-proxy change.**
  - Old clients draw it, because it arrives as an ordinary `cosmetics.nameplate`.
  - The count is a real count, so the limit key works as decided.
- Cons:
  - A user-owned banner can change its picture, so the denormalised-hash rule needs an exception
    (§5.1).
  - It needs one owner check at resolve time.

**(B) A field on the user, like the profile banner** (`users.name_banner_hash`).
- Pros:
  - It matches Charles's mental model.
  - "One per user" falls out of the shape.
  - A block keyed by user id would naturally survive a re-upload.
- Cons:
  - Old clients only draw it if it is still sent as `cosmetics.nameplate`. That means minting
    nameplate ids out of user ids, which every wear check, blocklist, clearing job and the
    moderation UI's "Unknown banner" would then have to special-case.
  - The profile banner's own pipeline (`EntityAssetService`, 480-2400 px, `feature_animated_banner`)
    is the wrong shape, so B reuses `NameplateImageService` anyway.
  - The count key degenerates to 0/1.
  - There is no wearer index, so replace and delete walk the user's guild list.
  - Every replace becomes a `users` write, and `users` rows are propagated widely.

**(C) Per-community personal uploads** (like the per-guild profile banner,
`guilds/{g}/users/{u}/…`).
- Pros:
  - Each community naturally governs what is uploaded into it.
  - There is no cross-community display question.
- Cons:
  - It contradicts "one per user" **[Charles]** and "use everywhere".
  - It multiplies uploads and storage by the number of communities.
  - It turns the display setting into an upload permission.
- **Rejected.**

**Recommended: (A)** with three refinements:
1. **Stable slot ids.** A user's personal banner id names the *slot*, not the picture. Replacing the
   picture keeps the id, and so does deleting and uploading again. A community's block of that id
   therefore keeps working whatever the user uploads next (§6.2). This takes B's one real advantage.
2. **A separate member column.** The personal choice gets its own member column, on top of the
   existing banner choice. That existing choice becomes the fallback wherever personal banners are
   not displayed (§5.3).
3. **A read at resolve time.** For personal banners only, the payload takes the hash from the row,
   read through a cache. It never trusts a denormalised hash. This makes "replace" and "remove"
   correct in every payload built afterwards, and it enforces ownership at resolve time.

## 5. The design

### 5.1 Data model (Cassandra-shaped; production runs the Postgres key-value backend, no DDL)

```
user_nameplates               PRIMARY KEY ((user_id), nameplate_id)      -- new
  user_id bigint, nameplate_id bigint, slot int, hash text, animated boolean,
  size_bytes int, created_at timestamp, updated_at timestamp,
  state text,          -- 'active' | 'deleting' | 'empty'
  version int

guild_nameplates_by_id        (new column)
  owner_id bigint      -- set only for personal banners; their guild_id is PERSONAL_SCOPE

guild_members                 (new column)
  personal_nameplate_id bigint

guild_personal_nameplate_wearers   PRIMARY KEY ((guild_id), user_id)   -- new
  guild_id bigint, user_id bigint, nameplate_id bigint

guilds                        (new column)
  nameplate_flags int  -- bit 0 HIDE_PERSONAL; bit 1 reserved for #1494 (section 5.4)
```

**Scope.** A new constant `PERSONAL_SCOPE = 1n` sits next to `INSTANCE_SCOPE` in
`packages/constants/src/CosmeticsConstants.ts`. A personal banner's `guild_nameplates_by_id` row has
`guild_id = PERSONAL_SCOPE` and `owner_id = <user>`. **[our call]**
- **Why not `0`.** Old code treats `guild_id = 0` as an instance banner, wearable by anyone.
- **Why `1` is safe on a rollback.** Old code sees `guild_id = 1`, asks
  `hasGuildMember(1, caller)`, gets false and answers `UNKNOWN_NAMEPLATE`. Nobody else can wear it,
  even on the old code.
- **No row in `guild_nameplates`.** Personal banners are listed per user from `user_nameplates`.
  Putting them in `guild_nameplates` would create one partition holding every user's banner.
- **Wearer index.** `nameplate_wearers` is reused for personal ids. A personal banner's wearers are
  only its owner's memberships.

**Ids, hash and URL**
- **The id.** A snowflake, allocated when slot *k* is first used and kept for the life of the
  account.
- **The hash.** Unchanged: `md5[0..8]` of the stored WebP, with `a_` when animated.
- **Storage and URL.** `nameplates/{id}/{digest}`, served at `{media}/nameplates/{id}/{hash}.webp`,
  with `?animated=true` for an animated banner. This is the same route and the same parser
  (`asset_path.rs`, `AssetKind::Nameplate`).
- **What the URL reveals.** It names no user. Replacing the picture gives a new digest, and so a new
  URL and a new cache key.

**Replace**
1. `NameplateImageService.prepare`, then `upload` to `nameplates/{id}/{newdigest}`.
2. Write the row's `hash`, `animated`, `size_bytes`, `updated_at` and `version` with a version check.
   Write the `by_id` row. Drop the local resolve cache entry (§5.5).
3. Queue `{kind: 'personal_replaced', nameplateId, oldHash}` (§5.6).
- The member rows are **not** written, because they hold no personal hash.
- **Amended 2026-11-28 (plans):**
  - Steps 1-2 run under a per-user lock held only for the row read and write, never for the encode.
    The write retires whatever hash is current at that moment, so of two racing replaces the last
    write wins and both earlier pictures are retired. A picture uploaded for a write that then does
    not happen (the slot was deleted meanwhile, or the row write failed) is retired the same way,
    never deleted directly.
  - The job is `{kind: 'personal_replaced', nameplateId}`: no `runAt`, no hash. The old picture's
    storage key goes into a KV sorted set of retired pictures, due `PERSONAL_NAMEPLATE_RETIRE_GRACE_MS`
    (2 min) later, and the id into a "settle" set due 15 s later (beyond the 10 s resolve cache of
    every process). A per-minute worker cron re-sends the member updates of each settled id once
    more (so an update another process built from its cache in those 10 s is overwritten), then
    deletes each due retired picture **only if no row names it again when the cron runs**. No
    delayed job exists: the worker's `runAt` is a NAK with delay that holds a lane slot.

**Delete (by the user or by an admin)**
1. Set `state = 'deleting'` and set `by_id.available = false`. From this moment the banner is in no
   new payload.
2. Queue `{kind: 'nameplate_deleted', nameplateId}`. It is the existing kind, and it walks
   `nameplate_wearers`.
3. At the end, a personal-aware `finishNameplateDeletion` deletes the media. It then sets
   `state = 'empty'` and `hash = null`, and **keeps** the slot row and the `by_id` row
   (`available = false`), so the id survives.
- **Amended 2026-11-28 (plans):** step 2 queues a new kind, `{kind: 'personal_deleted',
  nameplateId}`, not `nameplate_deleted`: an old worker's `finishNameplateDeletion` would delete the
  `by_id` row and lose the stable id, while it terminates a kind it does not know. Step 3 puts the
  picture into the retired set (checked when the cron deletes it), not a direct delete. Every
  personal job is also written to a KV "ledger" set and removed from it when it finishes; the
  per-minute cron queues again any entry 15 minutes overdue, so a job lost to a redeploy, a
  rollback or an old worker is run once a new worker is back.
- **Amended 2026-11-28 (review):** one ledger entry stands for every copy of a job (a second
  flip of the same community, the settle pass's second replace job), so a copy removes the entry
  only if no later copy was recorded after it: each job carries the score its ledger write gave
  (`ledgerAt`), and the entry goes only while it still has that score. Before, the first copy to
  finish removed it, and a later copy that was then lost was never queued again.

**Upload into an empty slot.** It reuses the lowest `empty` slot, and so its id. A slot in the
`deleting` state is not reused until its job finishes. An upload then is answered `503` with
`Retry-After: 5`, the existing `SERVICE_UNAVAILABLE` used by the encode queue. That answer needs no
new error code and none of the ~44 locale files. **[our call]**

**Who may wear it**
- **At save.** §5.3 step P2: the `by_id` row's `owner_id` must be the caller.
- **At resolve.** §5.5: `owner_id` must equal the member's user id.
- A member row that names someone else's banner, whatever its cause (a bug, a restored dump, a
  hand-edited row), is therefore never shown.

### 5.2 Format and validation

These are the cosmetics spec §5.2 rules, unchanged and **[orchestrator]**:
- PNG, JPEG, WebP, GIF or still APNG, at most `nameplate_upload_max_size` (4 MiB) and at least
  320×64.
- Header caps of 8 Mi px per frame and 48 Mi px in all.
- Cover-resized to 640×128, centre-cropped, stored as WebP (quality 85 for a still).
- At most 150 frames and 8 s, refused rather than cut short. At most 1.5 MiB stored.
- The NSFW verdict, when the media proxy has an endpoint configured, then banned hashes and the
  sha256 blocklist. The moderation surface is `'personal_nameplate'` (added to `ModerationContext`)
  with `userId` set, so the logs name the uploader.
- Banners share the 2 encode slots per process with community uploads.

**The size key.** `nameplate_upload_max_size` is guild-scoped today. Its scope becomes `both`
(`LIMIT_KEY_SCOPES`), so one admin setting governs both kinds of upload. It is resolved with the
user's context for a personal upload. **[our call]**

### 5.3 Wearing, and the fallback

**Model.** A membership has two banner slots:
- `nameplate_id`: the instance or community choice, as today;
- `personal_nameplate_id`: new.

**The rule a viewer sees:**

> the personal banner, if the member wears one here, the community displays personal banners, and the
> banner passes the resolve checks (§5.5); otherwise the instance or community banner chosen here;
> otherwise none.

The second slot is the **fallback**. In a community that hides personal banners, the wearer's row
shows the banner they chose there before, or an instance banner they pick as a "backup". Turning the
switch back on, or deleting the personal banner, brings the personal banner back, or leaves the
backup, with no action from the user. **[Charles, D2]**

The alternative is one slot, where a personal id simply goes in `nameplate_id` and the fallback is
nothing. It is simpler, but a user who presses "Use in all communities" with their own banner loses
every per-community choice they had made. Rejected.

**Routes and body** (one new optional field; an omitted field is unchanged):
- `PUT /guilds/{g}/members/@me/cosmetics`
  `{nameplate_id?, personal_nameplate_id?: id|null, name_font_id?}`
- `PUT /users/@me/cosmetics/everywhere` takes the same body. The answer gains `hidden_count`, the
  number of communities written that do not display personal banners:
  `{guild_count, skipped_count, hidden_count}`.
  - **Amended 2026-11-28 (plans):** its worker job carries the personal **slot**, not the banner id,
    since the job also carries the user id; the job reads the id from the user's slot row.

**Wear check for `personal_nameplate_id`** (added to `WearCheck.check`):
1. P1: `feature_member_cosmetics` is 1. This is the existing step 4, checked first as today.
2. P2: the `by_id` row exists, is available, has `guild_id = PERSONAL_SCOPE`, and has
   `owner_id = caller`. Anything else answers **`UNKNOWN_NAMEPLATE`**, so nobody learns that
   another user's id exists.
3. P3: the slot is within the caller's limit, `slot < max_personal_nameplates(user)`. A limit of 0
   answers `MISSING_PERMISSIONS`, as a per-minute key of 0 does.
4. P4: the target community does not block the id (`nameplate_blocklist`), else
   `NAMEPLATE_BLOCKED_IN_GUILD`. In "everywhere", such a community is skipped and counted in
   `skipped_count`.

**The display switch does not refuse a save.** A save in a community that hides personal banners is
stored and simply not displayed. The answer's member object shows the fallback, and the client
explains why (§8.1). The switch is a display rule, not a wear rule (§5.4). **[our call]**

**Rate limits.** Saving and "everywhere" count against `member_cosmetics_saves_per_minute` and
`member_cosmetics_everywhere_per_minute`, with the same counters as today. A save that sets several
fields counts once.

**The member write** (`writeLocked`). It is extended for the new column, in the same order as
today:
1. Add `nameplate_wearers(id, g, u)` and `guild_personal_nameplate_wearers(g, u)`.
2. Write the member row.
3. Remove the index rows of the previous id.

`clearPatch` gains personal matching: a `WornMatch {nameplateId}` that equals
`personal_nameplate_id` clears that column. So the existing `nameplate_deleted` and `blocked` jobs
clear personal banners with no new job kind.

**Moderator reset.** `DELETE /guilds/{g}/members/{u}/cosmetics`:
- `{nameplate: true}` (or an empty body) clears **both** banner slots, so an old client's "Reset
  banner and font" takes off what it saw;
- the new optional `{personal_nameplate: true}` clears only the personal slot.

The audit `MEMBER_UPDATE` gains a change on `personal_nameplate_id`. **[our call]**

**Blocklist.** Unchanged route. It accepts personal ids like any other id: they are not checked, so
nothing is revealed. The existing `blocked` job walks `nameplate_wearers(id, g)` and clears the
personal slot. The id is stable, so the block holds through any replacement or re-upload (§5.1).

**Leaving.** A member who leaves a community loses their choices there, as today.
`source_left` never matches personal banners: their source is `PERSONAL_SCOPE`, not a community.

**Your own choices.** The member object shows only what is displayed, so the picker cannot read the
fallback from it, or a personal choice that is hidden. Two read routes fix that:
- `GET /guilds/{g}/members/@me/cosmetics` (member of g) returns
  `{nameplate_id, personal_nameplate_id, name_font_id, personal_displayed: bool}`;
- `GET /users/@me/nameplates` (§5.7) returns `worn_in_count` per banner.

### 5.4 The community setting, and #1494

**The field.** `guilds.nameplate_flags`, an integer bitfield. It is emitted on the guild object as
`nameplate_flags` (~~omitted when 0~~ Amended 2026-11-28 (review): always sent, 0 included,
because the gateway merges a `GUILD_UPDATE` into the guild it holds, so a key left out at 0 kept a
cleared flag set there and in every later READY), so every member's client knows it. Changing it uses `PATCH
/guilds/{g}` with `{nameplate_flags}`, which needs **`MANAGE_GUILD`**, the permission the guild
PATCH and the blocklist already use. It is audited as `GUILD_UPDATE` with a change on
`nameplate_flags`. **[our call]**

| Bit | Name | Meaning when set | Status |
|---|---|---|---|
| 0 | `HIDE_PERSONAL_NAMEPLATES` | personal banners are not displayed here | this design |
| 1 | `HIDE_EXTERNAL_NAMEPLATES` | banners from other communities are not displayed here | reserved for #1494 |

**Default: displayed** (the bit clear). **[Charles, D1]**
- Charles asked for a setting "to decide if they display personal banners", which reads as opt-out.
  The feature is also invisible unless it is on somewhere.
- A clear bit also means that every existing `guilds` row, which has no field, is already on the
  default.
- **The alternative** is hidden by default (opt-in). It is safer against abuse, but personal banners
  would show almost nowhere until each community's admin found the switch. That alternative needs
  the bit inverted (`SHOW_PERSONAL_NAMEPLATES`), so the absent field still means the default.

**Where it is enforced: on the server, at resolve time.**
- `resolveMemberCosmetics` receives the guild's flags and leaves out the personal banner, falling
  back as in §5.3, when the bit is set.
- Every client therefore honours it, old or new, and so does any future web UI. A viewer never
  receives a banner the community chose not to show.
- **Client-side hiding was rejected.** Old clients would ignore it, and anyone reading payloads would
  still see the banner.

**Flipping the switch.**
1. The PATCH sends `GUILD_UPDATE`, as today.
2. It queues `{kind: 'personal_display_changed', guildId}`. This job walks
   `guild_personal_nameplate_wearers(g)` in pages of 100 and dispatches a `GUILD_MEMBER_UPDATE` for
   each wearer. There is no member write: the payload is rebuilt with the current flag.
- The job is idempotent. A flip back while it runs is harmless, because each dispatch reads the flag
  as it is then.
- **Amended 2026-11-28 (plans):** a community may change `nameplate_flags` at most 4 times per 10
  minutes (429 beyond), so a moderator cannot make the job walk a large community over and over.
  The walk is one job, in pages of 100, 10 updates in flight, with no delayed job.
- A stale index row, whose member is gone, is removed, as `clearWornCosmetics` does today.

**Display, not refuse.** A hidden personal banner stays chosen. Turning the switch back on brings it
back for everyone who had chosen it. That is what "display" means, and it needs no clearing job and
loses nobody's choice.

**Relation to #1494.** One setting model covers both:
- #1494's "Allow banners from other communities" becomes bit 1. It is the same field, PATCH, audit,
  guild-object key and job. Its resolve-time test needs **no read**, because the member row already
  holds `nameplate_source_guild_id`, which is compared with the member's guild.
- The client draws both as switches in one "Name banners" group (§8.3).
- #1494 as filed instead *refuses and clears*: a wear check plus the clearing job. **Recommended:
  give #1494 the same display semantics.** It is reversible and needs no job beyond
  `personal_display_changed`'s twin. Only the switch for bit 0 is built here; bit 1 is reserved.
  **[Charles, D3]** (#1494 stays its own issue: §11 D3 says why it is not nearly free).
- The per-id blocklist stays as the "refuse and clear" tool for a single banner.

### 5.5 What viewers receive

`cosmetics.nameplate` keeps its shape, and gains one optional key:

```
"cosmetics": {"nameplate": {"id": "…", "asset": "a_1f2e3d4c", "personal": true}, "name_font": …}
```

- **Today's Flaxative draws it unchanged.**
  - `NameplateRef` parses `{id, asset}` leniently, and the proto has no `deny_unknown_fields`.
  - It builds `nameplates/{id}/{hash}.webp`, which the media proxy serves.
  - That is wanted: the community's switch, the blocklist and the moderator reset are all enforced
    on the server, so an old client shows exactly what the community allows.
- **`personal: true`** lets a new client word its menus and picker ("this member's own banner"). It
  reveals nothing new: the member is visible, and the id appears in no catalogue anyway. Old clients
  ignore the key. **[our call]**
- **The web app** ignores the `cosmetics` key, as today.

**Resolve** (`resolveMemberCosmetics(member, guildFlags, requestCache)`)
1. If `personal_nameplate_id` is set, and `HIDE_PERSONAL` is clear, and the member's
   `feature_member_cosmetics` allows it, read the `by_id` row through a new per-process cache.
   - The cache matches `FONT_CACHE_TTL_MS`: 10 s, at most 4,096 entries, with reads batched per
     event-loop turn like `readUserBatched`.
   - Emit the personal banner, with the **current** hash from the row, if it is available, has
     `owner_id == member.userId`, and has `slot < max_personal_nameplates(owner)`. The owner is the
     member, whose user row the view already reads in a batch when a rule could change the key.
   - **Amended 2026-11-28 (plans):** and if the community's `nameplate_blocklist` does not hold the
     id. The guild is in hand for its flags, so this costs nothing, and a block then holds even if
     its clearing job ran on an old worker that does not know the personal column.
2. Otherwise, emit the `nameplate_id` slot exactly as today, from the denormalised hash, with no
   read.
3. Callers that hold the guild pass its flags. Others read the guild once per request through the
   request cache.

**Cost.** One cached point read per *distinct* personal banner per 10 s per process. A READY guild
load with 1,000 members, 300 of them wearing personal banners, costs at most 300 reads, batched,
once. Payload size is unchanged apart from `"personal":true`.

### 5.6 Lifecycle

| Event | What happens |
|---|---|
| User **replaces** the picture | New object; row hash updated; job `personal_replaced` walks `nameplate_wearers(id)` and dispatches `GUILD_MEMBER_UPDATE` in each community where it is displayed (skipping those with `HIDE_PERSONAL`); then (Amended 2026-11-28 (plans)) the per-minute cron re-sends those updates once more after 15 s, and deletes `nameplates/{id}/{oldHash}` at least 2 min after the replace, unless a row names it again then (§5.1). No `runAt`. |
| User **deletes** it | `deleting`, off every new payload at once; the `personal_deleted` job (Amended 2026-11-28 (plans)) clears every wearer (one update each); the picture goes to the checked retired set; slot kept `empty`. |
| **Instance admin removes** it | Same as delete, through `clear_fields` (§5.7). |
| Community **blocks** the id | Existing `blocked` job clears the personal slot in that community. |
| Community **hides** personal banners | Job `personal_display_changed` re-dispatches wearers there; choices kept. |
| Moderator **reset** | Clears the slot(s) in that community (§5.3). |
| User's `max_personal_nameplates` **drops to 0** (or below a slot) | Resolve stops emitting it at once for new payloads; choices and the picture are kept; the picker says so. No job: viewers who hold the member keep drawing it until their next update of that member. A real takedown is the admin removal. |
| `feature_member_cosmetics` 0 for the user | As today: no `cosmetics` key at all. |
| **Account deleted** | Membership rows go as today; a hook deletes the user's `user_nameplates` media and rows (alongside the existing account asset cleanup). |
| Wearer **leaves** a community | Their choices there go, as today. |

Every job reuses `clearNameplateWearers`, with ~~two~~ three new kinds (`personal_replaced`,
`personal_deleted` and `personal_display_changed`; Amended 2026-11-28 (plans)) added to its zod
union. Old workers terminate unknown kinds
("Unknown task type"), as the cosmetics deploy notes describe.

**Race:** a replace during a `personal_replaced` job. Each job dispatches from the current row, so
the last dispatch is always right, and each deletes only a hash that is no longer current.

### 5.7 Routes and limits

**User routes**

| Route | Body / response | Notes |
|---|---|---|
| `GET /users/@me/nameplates` | `{nameplates: PersonalNameplate[], limits: {max_personal_nameplates, upload_max_bytes}}` | `PersonalNameplate = {id, asset, animated, slot, worn_in_count}`; slots `empty` are left out |
| `POST /users/@me/nameplates` | `{image}` → `PersonalNameplate` | Fills the lowest empty slot, else a new slot while fewer than the limit; else `MAX_PERSONAL_NAMEPLATES` (400, new error); limit 0 → `MISSING_PERMISSIONS` |
| `PUT /users/@me/nameplates/{slot}` | `{image}` → `PersonalNameplate` | Replace the caller's slot; an empty or missing slot → `UNKNOWN_NAMEPLATE` |
| `DELETE /users/@me/nameplates/{slot}` | 204 | Always allowed, even at limit 0 (taking things off is always allowed, as `WearCheck` says) |

**Amended 2026-11-28 (plans):** the replace and delete routes name the caller's **slot** (0, 1, …),
not the banner id. A path is written to the edge's access logs next to the caller's address; a
banner id there would pair the uploader with a banner every viewer sees. A slot names nothing
outside the caller's own account.
| `GET /guilds/{g}/members/@me/cosmetics` | `{nameplate_id, personal_nameplate_id, name_font_id, personal_displayed}` | For the picker (§5.3) |

**Changed routes**
- `PUT /guilds/{g}/members/@me/cosmetics` and `PUT /users/@me/cosmetics/everywhere` gain
  `personal_nameplate_id` (§5.3).
- `DELETE /guilds/{g}/members/{u}/cosmetics` gains `personal_nameplate`.
- `PATCH /guilds/{g}` gains `nameplate_flags`.

**Limits**

| Key | Scope | Default | Admin page label | Meaning |
|---|---|---|---|---|
| `max_personal_nameplates` | user | 1 | "Personal Name Banners" (category `expressions`, unit count) | 0 turns uploading and display off for matching users **[orchestrator]** |
| `nameplate_upload_max_size` | guild → **both** | 4 MiB | unchanged | also caps personal uploads |
| `member_cosmetics_saves_per_minute`, `member_cosmetics_everywhere_per_minute` | user | 10, 3 | unchanged | also count personal saves |

The admin panel's limits page lists keys from `LimitConfigMetadata.ts`, so the new key gets its row
with no panel code.

**Route rate limits** (new buckets in `GuildRateLimitConfig.ts`'s user section)
- `user:personal_nameplate:upload`: POST and PUT together, **5 per 10 minutes**. Each replace fans
  out up to a guild count (≤ 200) of member updates, so a tighter limit than the profile banner's
  25 per 30 min is right. **[our call]**
- `user:personal_nameplate:delete`: 10 per 10 minutes.
- `user:personal_nameplate:list` and `guild:member_cosmetics:get`: 30 per 10 s.

**Capability.** Advertised when `memberCosmeticsAvailable()` is true and `max_personal_nameplates`
is above 0 for someone:
- `features.personal_nameplates: true` in discovery;
- `"personal_nameplates"` in READY `gateway_features`, next to `member_cosmetics`.

It is a **separate flag**, not an extension of `member_cosmetics`. Today's fork build advertises
`member_cosmetics` without these routes, and the client's rule is "the server emits the capability,
the client never pokes servers that do not have it". **[our call]**

**Amended 2026-11-28 (plans):**
- The flag is per instance, not per user: a user whose limit is 0 still sees their old banner and can
  delete it (§8.1); the limit itself comes from `GET /users/@me/nameplates`.
- READY lists `personal_nameplates` only when the API's session data **opts in**
  (`enabled_gateway_features: ["personal_nameplates"]`) and `disabled_gateway_features` does not
  remove it. An old API behind a new gateway sends no opt-in, so no READY advertises routes the API
  lacks during a rolling deploy or a rollback.
- The client sends a personal request or field only after **this connection's** READY listed the
  feature: not from discovery alone, not from a cached READY, and not between a reconnect and its
  READY (a RESUMED keeps the READY it resumes).

**Admin**
- `clearUserFields` gains the field `personal_nameplate`, with ACL `user:update:profile`, the
  existing enforcement basis, and the audit `clear_fields`. It deletes every personal banner of the
  user (§5.6).
- The admin user response gains `personal_nameplates: [{id, asset, animated}]`.
- The panel's user page shows a preview, and lists "Personal name banner" among the fields it can
  clear.
- **Stopping one user from uploading again** ~~needs no new code: a trait and a limit rule at 0~~.
  **Amended 2026-11-28 (plans):** that does not work. A limit rule with filters only ever *raises*
  a value (`applyRuleToResolvedLimits` takes the larger), so a trait rule at 0 leaves the user at
  the default 1. Instead the code checks one trait itself: an admin gives the user the trait
  `no_personal_nameplates` (`user:update:traits`), and uploads, replaces and saves of a personal
  banner then answer `MISSING_PERMISSIONS`. The admin removal takes down what is there. Turning the
  feature off **for everyone** means `max_personal_nameplates` at 0 **in every rule that mentions
  it** (the stock `premium` rule included). The Admin docs page and the deploy notes say both.
- Panel work is in the fork's admin crate (`fluxer_admin/src/routes/users*.rs`, templates), which
  the fork already builds.

**Errors**
- New: `MAX_PERSONAL_NAMEPLATES` (400), with its i18n entries like `MAX_GUILD_NAMEPLATES`.
- Reused: `UNKNOWN_NAMEPLATE`, `NAMEPLATE_BLOCKED_IN_GUILD`, `MISSING_PERMISSIONS`,
  `INVALID_FORM_BODY` (with the `NAMEPLATE_*` validation codes), `CONTENT_BLOCKED`,
  `EXPLICIT_CONTENT_CANNOT_BE_SENT`, and `SERVICE_UNAVAILABLE` (503 with `Retry-After`).

**Docs and OpenAPI.** Add a "Personal name banners" section to
`fluxer_docs/.../http-api/member-cosmetics.mdx`, add the guild field to the guild docs, add the
capability to the instance docs, and regenerate `openapi.json`.

## 6. Moderation and abuse

### 6.1 The controls

| Who | Control | Effect |
|---|---|---|
| Community (`MANAGE_GUILD`) | "Show members' own banners" off | No personal banner displayed here, for everyone, reversibly |
| Community (`MANAGE_GUILD`) | Block one member's banner ("Block this banner here", existing menu) | That person's personal banner (the slot id) refused and cleared here, **through any replacement or re-upload** |
| Community (`MANAGE_NICKNAMES`) | "Reset banner and font" (existing menu) | Cleared here; they may choose it again |
| Instance admin (`user:update:profile`) | Clear field "Personal name banner" | Deleted everywhere, under an enforcement record if wanted |
| Instance admin | The trait `no_personal_nameplates` (one user), or the key at 0 in every rule (everyone) | That user may not upload or wear one; with the key at 0 nobody may upload or display (Amended 2026-11-28 (plans), §5.7) |
| Upload pipeline | NSFW (if an endpoint is configured), banned hashes, sha256 blocklist | Refused at upload |
| Any user | Existing user report (profile) | No new report type |

### 6.2 Why stable slot ids

The blocklist is keyed by banner id. If every upload had a new id, deleting and re-uploading would
step around any community's block in seconds. With one id per slot, the block follows the person.
With the default limit of 1, a user has exactly one id. A user with a higher limit has a few.

### 6.3 Report flow

A cheap extra, **in scope if it stays cheap**: when the server snapshots a reported user's profile
for the admin's report view, include the personal banner's current URL, so the admin sees the
picture that was reported even if it was replaced since. Anything more is a non-goal: no
"report this banner" item, and no report category.

### 6.4 What "removed" really means

URLs are content-hashed, `nameplates/{id}/{digest}.webp`, and served with
`Cache-Control: public, max-age=31536000`. After a replace, a delete or an admin removal:
- **New payloads** stop naming the old picture within about 10 s on every API process. That is the
  resolve cache; the process that handled the request forgets at once.
- **Clients holding the member** get a `GUILD_MEMBER_UPDATE` from the job, usually within seconds,
  in every community where the banner was displayed. An up-to-date Flaxative then stops drawing it.
- **The object** is deleted from the bucket by the per-minute cron (Amended 2026-11-28 (plans)),
  at least 2 min after a replace or after a delete's wearers are cleared, and only if no row names
  it again by then. After that the media proxy answers 404, except from its own
  TTL-bounded byte cache, which keeps serving it for at most that TTL. A CDN purge (`purgeQueue`) is
  queued only if the instance has one configured. Whether anything in front of Charles's media host
  caches is to be checked at deploy; this design does not assume it.
- **Anyone who already fetched it** keeps the bytes: any HTTP cache, browser, or client disk cache,
  for up to a year by the header. So does anyone who saved the URL, until the object is deleted.
  Flaxative's own disk cache (256 MiB LRU, keyed by URL) is handled by the client step in §8.4.

So "removed" means **no longer shown in up-to-date member lists, and no longer fetchable from the
instance after a short grace**. It does not mean "unseen" or "recalled". The admin docs and the
user-facing delete confirm say so in plain words.

- **Amended 2026-11-28 (review):** account deletion no longer goes on when removing the account's
  banners fails (the slot lock held by an upload in flight, a KV or database error): the deletion
  job fails and is retried, since nothing else would ever finish that step once the account is
  gone. A limit at 0 (one user or everyone) sends no event: clients and gateways holding a member
  keep drawing its banner until that member's next update, so the real takedown is the admin
  removal. The retired picture is deleted at least 2 minutes after it was retired, later when the
  cron (100 pictures a run) has a backlog.

## 7. Compatibility

**Old Flaxative on a new server**
- It draws personal banners exactly as allowed (§5.5).
- It cannot upload, and shows nothing for personal banners in its picker: the worn id matches no
  tile.
- Its "Remove" clears only the community slot, so a user who also uses a new client may still show
  their personal banner. The new client's picker explains this, and an old client never creates the
  situation alone.
- Moderators on an old client can block and reset personal banners with today's menus.

**New Flaxative on a server without `personal_nameplates`**, including today's fork build and
upstream: no "Your banner" card, no switch, no personal request, nothing else changes.

**Web app.** Unchanged: it ignores `cosmetics` and the guild's `nameplate_flags`.

**Multi-instance.** Personal banners belong to an account on one instance: nothing crosses
instances.
- The flag, the personal list, and each community's flags live in that account's `Session` and
  store.
- The image cache keys by URL, and each URL names its media host.
- A user with accounts on two instances uploads twice.

**Rollback of the server**
- Personal choices vanish from payloads, because the old code does not know the column.
- `PERSONAL_SCOPE` rows cannot be worn by anyone (§5.1).
- Jobs of the new kinds terminate.
- Redeploying brings everything back.
- **Amended 2026-11-28 (plans):** the plans state every mixed-version pair of a rolling deploy
  (server plan, "Mixed versions and rollback"). In short: queued retired pictures are never deleted
  by old code (only the new cron deletes them, after its check), lost personal jobs are queued again
  from the ledger after the roll forward, the personal column survives old code's member writes
  (the Postgres key-value backend merges a row's columns), and READY advertises the feature only
  while a new API opts in. The deploy notes for this release follow
  `.forgejo/DEPLOY-member-cosmetics.md`.

## 8. Client (Flaxative)

### 8.1 Picker: "Your banner"

The picker gains a **"Your banner" card** above the "Name banner" tiles, in both hosts: the "Edit
community profile" sheet and Settings → Profile → "Name style". It shows only with
`Session::personal_nameplates`.

```
Your banner                                              1 / 1
[ 320×64 still, animates on hover ]   [Replace…] [Delete]
( ) Wear it here                       ← sheet; "Use in all my communities" on the Profile card
Forked doesn't show members' own banners. Members here see the banner below instead.
Name banner — shown here when your own banner isn't
[ None ] [ Aurora ] …
```

**Empty card.** It shows an "Upload banner…" tile. Upload reuses the Banners tab's flow, moved into
a shared module:
1. the system file dialog;
2. the shell reads the file;
3. the preview is cut to 5:1 from the middle (`centre_crop`), at real row size, in both themes;
4. "Upload".

The store checks the type and the size (`upload_max_bytes` from `GET /users/@me/nameplates`) before
sending.

**Crop.** There is no adjustable crop: the profile banner has none, and the server centre-crops.
The preview shows exactly what will be stored. Pan and zoom are a later extra.

**Filled card**
- **"Replace…"** runs the same flow. Its confirm text: "Your new banner replaces this one in every
  community where you wear it."
- **"Delete"** asks first: "Delete your banner? It comes off in every community where you wear it."
  Its fine print: "People who already loaded it may still have a copy."
- An animated banner plays on hover only. Under reduced motion it stays still.

**Wearing**
- **In the sheet**, a "Wear it here" switch. It is a draft, like a tile pick, sent with Save as
  `personal_nameplate_id`.
- **On the Profile card**, "Use in all my communities" sends it through `everywhere`. The result line
  extends `everywhere_text`: "Applied in 12 communities. 2 don't show members' own banners; your
  banner below shows there."
- **The tiles** keep choosing the community slot. While "Wear it here" is on, their title reads
  "Name banner — shown here when your own banner isn't".

**When the community hides personal banners** (`nameplate_flags` bit 0, or
`personal_displayed: false`), the card says:

> "{Community} doesn't show members' own banners. Members here see the banner below instead."

The switch stays usable, with the explanation that it takes effect if the community turns them on.

**Sample rows.** They preview what the community will display, following the §5.3 rule, not what was
merely picked.

**Other states**
- At limit 0 (`max_personal_nameplates: 0`) the card is hidden. If the user still has a banner from
  before, the card shows it with: "Your instance doesn't allow personal banners on your account
  right now. It isn't shown anywhere." **Delete** stays available.
- **Errors** reuse `CosmeticsError`: Blocked ("This community blocks your banner."), Unknown, and
  RateLimited with the wait. They add `MaxPersonal`, and `Busy` for a 503 with `Retry-After` ("Your
  old banner is still being removed. Try again in a moment.").
- **Opening the picker** fetches `GET /users/@me/nameplates`. In the sheet, it also fetches
  `GET /guilds/{g}/members/@me/cosmetics`. Both go in `ApiRequest::is_cosmetics()`, gated on both
  flags.

### 8.2 Store and protocol

- **`fluxer-proto`**
  - `NameplateRef.personal: bool` (lenient, default false).
  - `Guild.nameplate_flags: u32` (lenient, default 0).
  - `PersonalNameplate`, `PersonalNameplates`, `MyGuildCosmetics`.
  - `SetCosmetics.personal_nameplate_id: Patch<Snowflake>`.
  - `ResetCosmetics.personal_nameplate`.
  - `EverywhereResult.hidden_count`.
- **`Session::personal_nameplates: bool`**, ~~set like `member_cosmetics`: from discovery, then
  replaced by every READY~~ (Amended 2026-11-28 (plans)): it is the answer of the last **live**
  READY (`personal_nameplates` listed, §5.7), kept across a disconnect so the card does not flicker,
  never set by discovery alone or by a cached READY, and false after logout (`session.rs`). What
  *sends* is gated on `Session::personal_nameplates_live()`: that answer **and** the gateway live on
  the connection that gave it (READY, or a RESUMED of it). Between a disconnect and the next READY
  the card's buttons are disabled and nothing personal is sent; a new READY without the feature
  drops every personal draft.
- **`Cosmetics.personal`**: `Unknown | Loading | Loaded {nameplates, limits} | Failed`. It is
  forgotten at READY, and refreshed after every upload, replace or delete answer.
- **Actions:** `UploadPersonalNameplate`, `ReplacePersonalNameplate`, `DeletePersonalNameplate`,
  plus the new fields on `SaveCosmetics`, `CosmeticsEverywhere` and the reset.
- **Selectors:**
  - `picker_banners` marks the personal tile;
  - `row_banner` is unchanged (the server already resolved what to show);
  - a new `personal_card(app, guild)` returns the card's model.

### 8.3 Community settings switch

In **Community settings → Moderation**, a "Name banners" group sits above "Banners from other
communities". It shows only with `personal_nameplates` and `MANAGE_GUILD`:

```
Name banners
  Show members' own banners                                         (switch)
  Members can upload a banner of their own and wear it in every community that shows them.
  Turn this off to show only instance and community banners here. Choices are kept.
```

- It is a `FieldEdit` of the tab's form, sent with "Save changes" on the bar (`PATCH /guilds/{g}`
  with `nameplate_flags`), like "Require 2FA". It keeps bit 1 as it was.
- #1494's switch, "Show banners from other communities", would be the second row of the same group.
- **Member menu.** For a member whose `NameplateRef.personal` is set, "Block this banner here"
  reads "Block this member's banner here". Its confirm says: "Their own banner is blocked here, and
  so is any picture they upload in its place." "Reset banner and font" is unchanged.

### 8.4 Drawing and cache

- **Drawing.** There is no drawing change (`widgets/nameplate.rs`). A personal banner is a
  `NameplateRef`.
- **Cache.** When a member update replaces or removes a `personal: true` ref, the store emits a
  `ForgetMedia` effect for the old still and animated URLs. The image cache drops them from memory,
  and from disk (`images.rs` `forget`, with a disk counterpart in `fluxer-platform`), so this client
  stops holding a picture the owner or a moderator removed. **[our call]**
- **Allow-list.** Restricted loads keep enforcing the media-host allow-list. The URL is the same
  shape.

### 8.5 Instance admin

Flaxative has no instance-admin page (#1493). The new limit key is edited on the server panel's
limits page, and the admin removal is done on the panel's user page. Nothing in Flaxative.

### 8.6 Goldens and accessibility

**Goldens** (Dark and Light), in `crates/fluxer-ui/tests/`:
- `cosmetics-picker-personal-empty`;
- `cosmetics-picker-personal` (filled, "Wear it here" on);
- `cosmetics-picker-personal-hidden` (the community hides them);
- `cosmetics-picker-personal-upload-crop`;
- `profile-name-style-personal`;
- `guild-settings-moderation-name-banners` (the switch);
- `member-menu-cosmetics-personal`;
- `member-list-personal-banner`. It must match `member-list-banner` pixel for pixel apart from the
  picture, to show that drawing does not change.

**Accessibility**
- The card's tile has the accessible name "Your banner" (or "Your banner, animated").
- The switch has a visible label, and its description is plain text, not a tooltip.
- The explanation line is real text in the focus order, after the switch.
- "Delete" and "Replace…" are reachable by keyboard, and their confirms take focus.
- The crop preview has a text alternative: "Preview of your banner, cut to 5:1 from the middle".
- Reduced motion stops all previews.
- The contrast test of cosmetics spec §5.9 already covers any picture.

## 9. Rollout

**Order**
1. **Server, one fork PR.** It contains:
   - the tables and columns, `PERSONAL_SCOPE` and the limit key;
   - the routes, the wear check, resolve and the jobs;
   - `nameplate_flags` on guilds, `clear_fields` and the admin response;
   - the panel preview and the clear field;
   - the capability, docs, OpenAPI and tests.

   It is deployed like member cosmetics (pin, apply; no schema step on the Postgres KV backend).
   Until a client ships, the only visible change is the limits page row.
2. **Client, after the deploy.** Each step gets its own issue under a new milestone, interfaces
   first:
   1. the proto types and the capability flag;
   2. the store and actions;
   3. the shared upload module, moved out of the Banners tab;
   4. the picker card and the Profile card;
   5. the Moderation switch and the menu wording;
   6. cache forgetting;
   7. goldens.

**Capability-flagged throughout.** A client step that lands before the server deploy is invisible.

**Server tests** (vitest, beside `cosmetics/tests/*`)
- **Upload:** still and animated; every refusal of `NameplateImageService`; limit 0; full slots;
  reuse of the lowest empty slot; 503 while a slot is deleting.
- **Replace:** keeps the id; new digest; the job dispatches only where displayed; the old object is
  deleted only after `runAt` and only if not current.
- **Delete and admin `clear_fields`:** wearers cleared; slot kept empty; the same id after a
  re-upload; the audit entry.
- **Wear check:** the owner only (another user gets `UNKNOWN_NAMEPLATE`); `slot < limit`; blocked;
  "everywhere" `skipped_count` and `hidden_count`; per-minute keys.
- **Resolve:**
  - `HIDE_PERSONAL` gives the fallback;
  - an `owner_id` mismatch is never emitted, even from a hand-written member row;
  - the current hash comes from the cache;
  - `personal: true`;
  - nothing is emitted at limit 0;
  - a member with no personal choice costs no read.
- **Switch:** `PATCH` needs `MANAGE_GUILD`; `GUILD_UPDATE` audit; the job dispatches every wearer
  and removes stale index rows.
- **Moderator reset:** `{nameplate}` clears both slots, `{personal_nameplate}` clears one.
- **Blocklist:** a blocked personal id is cleared and stays blocked after a replace and after a
  re-upload.
- **Rollback safety:** an old-shape `WearCheck` given a `PERSONAL_SCOPE` row refuses it.
- **Capability:** discovery and READY flags follow the key.
- **Gateway:** `member_cosmetics_features_tests.erl` gains `personal_nameplates`.
- **Media proxy:** no change; one test confirms a personal banner's URL parses as a nameplate.

**Client tests**
- **Proto:** parsing with and without the new keys, plus garbage values.
- **Capability:** zero personal requests without `personal_nameplates`, with `member_cosmetics` on
  or off.
- **Store:** state transitions, the error mapping, and the effects that forget media.
- **Selectors:** the precedence preview of §5.3.
- **Goldens:** those of §8.6.

**Devserver fakes** (`crates/fluxer-devserver/src/cosmetics.rs`)
- the discovery and READY flag;
- the four `/users/@me/nameplates` routes and `GET @me/cosmetics`;
- the PATCH field and a community with `HIDE_PERSONAL` set;
- a persona wearing an animated personal banner, through `nameplate_frames`;
- a timeline event that replaces it, to exercise the forget effect.

## 10. Non-goals

- Personal name fonts. A free-form crop. A report category.
- Personal banners outside the member-list row.
- A web-app UI.
- A Flaxative instance-admin page (#1493).
- A per-user "default for new communities" (#1496). Personal banners follow Q5 of the cosmetics
  spec: "Use in all communities" applies to the communities the user is in now. **Amended
  2026-12-02 (#1541):** Q5 is overruled; the choice, personal slot included, is kept as the user's
  default and worn in communities joined later (cosmetics spec §5.6).
- Gating by premium or `feature_animated_banner`.
- Building #1494's bit 1. It is reserved and designed here, and built in its own issue.

## 11. Decisions (were: questions for Charles)

Charles answered on 2026-11-28 with **"Go"**, taking the recommended default of each question.
These are now **[Charles]** decisions:

- **D1 (2026-11-28, "Go"): communities show personal banners by default.** The default taken is
  *yes*: `HIDE_PERSONAL_NAMEPLATES` (bit 0) is clear, so every existing community, whose `guilds`
  row has no `nameplate_flags`, displays them, and a community's admin turns them off. The
  opt-in alternative (`SHOW_PERSONAL_NAMEPLATES`) is not built.
- **D2 (2026-11-28, "Go"): where a community hides personal banners, the member's row falls back
  to their community or instance banner choice there.** The default taken is *yes*: the two-slot
  model of §5.3 (`nameplate_id` is the fallback, `personal_nameplate_id` the personal choice).
- **D3 (2026-11-28, "Go"): the planned "banners from other communities" switch (#1494) will hide
  reversibly too**, with the same display model (choices kept, nothing cleared), as bit 1
  (`HIDE_EXTERNAL_NAMEPLATES`) of the same field. The default taken is *yes*.
  - **#1494 itself stays out of scope** of this work: it is **not** nearly free once bit 1 exists.
    The resolve-time test is free (§5.4), but a flip of bit 1 must re-send the member update of
    every member of the community wearing a banner from another community, and no index finds
    them: `nameplate_wearers` is keyed by banner, and walking the community's `guild_members`
    partition is the whole-partition read the plans forbid. It needs its own index
    (`guild_external_nameplate_wearers`, kept by the member write like
    `guild_personal_nameplate_wearers`) and its own switch, so it is built in #1494.
  - Until then the server **refuses** any `nameplate_flags` bit other than bit 0
    (`INVALID_FORM_BODY`) and keeps the stored value's other bits, and the client sends back
    every bit it received (Amended 2026-11-28 (plans)).
