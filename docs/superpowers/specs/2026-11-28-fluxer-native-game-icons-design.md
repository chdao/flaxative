# Fluxer Native — Game icons on game activity (design)

Date: 2026-11-28. Status: **approved by Charles on 2026-11-28** (his answers are §11). Plans:
`docs/superpowers/plans/2026-11-28-game-icons-server.md` (the fork) and
`docs/superpowers/plans/2026-11-28-game-icons-client.md` (Flaxative). It revisits the game
activity spec's non-goal "Game art downloaded from anywhere (§8)"
(`2026-11-21-fluxer-native-game-activity-design.md`, cited as *Activity §n*) and its deferred
row "Game art" (*Activity §16*). It covers both halves: the server fork
(`git.forked.io/charles/fluxer`, read only for this document) and Flaxative
(`charles/fluxer-native`).

Decisions are marked like this:
- **[Charles]**: Charles decided it, and it is binding.
- **[orchestrator]**: the orchestrating session decided it when it assigned this design.
  Charles may overrule it.
- **[our call]**: this design chose it. Charles may overrule it.

Paths:
- Server paths are relative to the fork's `origin/main` at `6f3713f15` (member cosmetics merged,
  #26 and #27). They were read with `git show` / `git grep` in `~/src/fluxer`. That checkout was
  not changed.
- Client paths are relative to `origin/settings` of `~/src/fluxer-native` (`257d7f2e7`).

Evidence marks, as in *Activity*:
- **source**: read in the server or client tree.
- **probe**: a request this design made to Steam's public endpoints on 2026-11-27 (§3.3). No
  request went to `fluxer.forked.io`.
- **doc**: read in a primary document.
- **secondary**: community posts or third-party code only.
- *(unverified)*: none of these.

---

## 1. Intent

**[Charles, 2026-11-28]** "Game icons should be shown in the activity bar." That means a small
**square** game icon, as Discord shows one, in two places:
- the member list's game block (the "Playing" lines of #1413);
- the "Playing" card of the profile popout and the profile modal.

Cover art is not wanted. **[Charles]** (Amended 2026-11-28, #1523: a larger square picture cut
from the game's Steam cover is now drawn where the server has one; see §7.7. Amended
2026-11-29: the member list shows it on Activity cards above the groups, not in the rows; see
§7.8.)

## 2. Goals, non-goals

**Goals**
- G1: A Steam game shows its own square icon in the member list's game block and in the profile
  card.
- G2: A viewer's client never contacts Steam or any other third party. The icon always comes from
  the instance's media host. **[orchestrator]**
- G3: Steam-detected games only, at first. Hand-added games, and Steam games without an icon, get
  a generic controller glyph in the same square. **[orchestrator]**
- G4: The existing switches hide everything, including the icon. That means "Detect the games I
  run", "Show what I'm playing to others", the per-game "Show as activity" switch, the invisible
  status and streaming privacy (*Activity §9*). There is no new switch. **[orchestrator]**
- G5: The feature is capability-flagged like `features.member_cosmetics`: discovery plus READY,
  with no probing. A client against a server without it looks exactly as it does today.
  **[orchestrator]**
- G6: The instance admin can turn it off.

**Non-goals**
- Cover art, capsules, heroes and logos. **[Charles]**
- Rich presence: state, party or assets that the game supplies. A Discord RPC socket.
- Other launchers (Epic, GOG, Battle.net, Lutris, Heroic). Their games are hand-added and get the
  glyph (*Activity §6.1, §6.2, §16*).
- Icons in the DM list, friends list, voice rows, call tiles and the own user-area line. These
  places keep the controller glyph. **[Charles, 2026-11-28]** "not sure about this, lets get
  back to that later": a follow-up to raise with him after v1 ships (§11 D3, §12).
- The web client drawing icons. It ignores the new keys (§5.4).
- A Steam Web API key, account linking or library reading (#871, shelved).
- Uploading icons from players' machines (Approach B, §4).

## 3. What exists today

### 3.1 Flaxative (source)

**The game's identity stays on the machine.**
- `fluxer-core::games::settings::GameKey` is `Steam(u32) | Exe(String)`.
- `games::ports::Source` is `Steam | Added` (append-only).
- `SeenGame { key, name, source, pids, started_ms }`.
- *Activity §9.4* rules that "only two things ever leave the machine": the display name and the
  start time. App ids are named as never sent and never logged. `Debug` of these types prints
  kinds and counts only.

**The wire activity.**
- `fluxer-proto::models::activity::Activity { kind: ActivityKind, name, started_at:
  Option<Timestamp> }`.
- Readers are lenient (`Activity::from_json`). Unknown members are ignored, so an older
  Flaxative reads a richer entry without harm.
- `Debug` prints `Activity(Playing)`.

**Where an activity is drawn.**
- **Member list** (`screens/main/member_list.rs`): `game_block()` gives the `GameBlock { name,
  clock }`. `member_row` puts `game_name_line` (14 px on an 18 px line, `GAME_SIZE`) under the
  name and the custom status. Under that, `clock_line` draws a green 14 px
  `IconName::GameController` and the monospace clock. `game_row_height` adds the lines up, and
  the viewport maths (`visible_rows`) depends on it.
- **Profile popout and modal** (`profile_popout.rs`): `activity_card()` gives `ActivityCard {
  title, name, time }`. `activity_card_view` draws "PLAYING" above a row of a 16 px controller
  (`text_tertiary`), the name (13 px) and the time. `profile_modal/overview.rs:45` reuses it.
- **Both** read `status_popout::activity(app, user_id)`. For other users that is
  `presence::activity_of`. For the own user it is `rules::broadcast`, because the gateway never
  echoes a user's own presence.
- Goldens: `ACTIVITY_SCREENS` in `crates/fluxer-ui/tests/screenshot_suite.rs` (27 names:
  `activity_member_block_*`, `activity_profile_card*`, …).

**Capability flags.**
- `Session::presence_activities` and `Session::member_cosmetics` (`fluxer-core/src/session.rs:127,
  138`) are set from discovery (`WellKnown::member_cosmetics`) and replaced by every READY
  (`ReadyPayload::member_cosmetics`, `gateway_features`).
- They are false after a logout. There is no probe (member cosmetics spec §5.7, Charles's rule:
  "make sure the server emits that capability to the client so that we don't poke servers that
  don't have it").

**Restricted media loads** (member cosmetics, Decisions 5 and 6).
- `ImageLoader::load_restricted(url, RestrictedKind)` checks `MediaHttp::allows` before any
  request. `RestrictedKind` is `NameplateStill | NameplateAnimated | Font`. Redirects are
  followed only within the same origin and only to media hosts (`MediaHttp::restricted_client`).
- The body is capped while it streams (`restricted_cap`: `NAMEPLATE_MAX_BYTES` 1.5 MiB,
  `FONT_MAX_BYTES` 1 MiB). The header is checked against fixed dimensions before any pixel is
  decoded (`NAMEPLATE_MAX_WIDTH`/`HEIGHT`).
- The disk key is prefixed per kind (`restricted_key`: `r:plate-still:` …). A final failure is
  `ImageError::refused` and is not retried. Other failures are retried (`RETRY_ATTEMPT_LIMIT` 2,
  1 s growing to 10 s).
- `DecodeKind` (`fluxer-platform/src/decode_pool.rs`) bounds each server image's canvas by what
  it is for: `Icon` 1024, `Emoji` 512, `Banner` 2400, and so on. `of_url` maps path segments to
  kinds.

**Icons.** `theme/icons.rs:283`: `GameController => "game-controller-fill"`.

### 3.2 The fork (source)

**How an activity travels.**
1. Client → gateway, in Identify or op 3. `presence_update.erl:maybe_handle_activities` passes the
   input to `presence_activities:parse_input`. **`parse_playing` keeps only `type`, `name` and
   `started_at`. Unknown keys inside an entry are not kept**
   (`fluxer_gateway/src/presence/presence_activities.erl:36-83`).
2. When the input changed, the gateway calls the API **synchronously** in the user's presence
   process, through the `validate_activities` RPC (`presence_activities_validation.erl`). The RPC
   timeout is 10 s (`gateway_rollout_config.erl:86`).
3. The API's `PresenceActivitiesValidator` runs the limited-account check and the moderation scan
   on the name. It returns `{type, name, started_at?}` (`fluxer_api/src/api/user/services/
   PresenceActivitiesValidator.ts`). The zod schema is in
   `packages/schema/src/domains/user/PresenceActivitySchemas.ts`.
4. The gateway parses the response with `parse_input` again and stores it per session, with
   `activities_input` and `activities_seq`. An unchanged input costs no RPC. A refusal clears.
5. Publishing: `presence_activities:merge/1` takes the latest set among online, idle and dnd
   sessions. `visible/3` hides activities while offline, invisible or profile-restricted, and
   re-parses with `parse_input`.

**The media proxy** (`fluxer_media_proxy`).
- `server/asset_path.rs:parse_standard_asset_path` maps `prefix/owner/hash.ext` onto an
  `AssetKind`. `"nameplates"` was the last one added. `constants.rs:dims_for` gives each kind its
  min and max size (`Nameplate` 320 to 640).
- External images use the signed path `external/<sig>/<url>`
  (`server/external/*`, `fluxer_common::external_media_path`). They are fetched under
  `public_net_policy` (the SSRF guard) and cached in the transform cache with
  `transform_cache_ttl_ms`.
- The API asks the proxy about an external image with `getMetadata({type: 'external', url,
  with_base64, nsfw})` (`fluxer_api/src/api/infrastructure/IMediaService.ts`). That returns the
  format, width, height, NSFW verdict and the bytes.

**Outbound fetches from the API.** `IUnfurlerService.fetchExternal({method, url, headers, body})`
goes through `fluxer_unfurl` and its `network_policy.rs` (`IUnfurlerService.ts:17-47`; the
Bluesky OAuth client uses it). The API itself never opens sockets to the internet.

**Capability and the admin switch.**
- `InstanceController.ts:129-142` publishes `features.{presence_activities: true,
  member_cosmetics: memberCosmeticsAvailable(), soundboard: true}`.
- READY's `gateway_features()` is `[presence_activities, member_cosmetics]`, minus
  `disabled_gateway_features` (`session_ready_dispatch.erl:152-173`). That is how
  `member_cosmetics` disappears when the limits turn it off for everyone.
- Limits: `packages/constants/src/LimitConfigMetadata.ts` (key, scope, category) and
  `packages/limits/src/LimitDefaults.ts`. The admin limits page lists them from the metadata.
  `feature_member_cosmetics` (scope `user`, default 1) and the #27 per-minute limits are the
  model.

**Web client.** It copies known fields only, so new keys are ignored (member cosmetics §3.1).

### 3.3 Steam's endpoints (probe and doc, 2026-11-27)

Checked by hand with `curl`, using Hades (1145360) and Valheim (431960):

| Endpoint | Key? | Gives a square icon? | Result |
|---|---|---|---|
| `store.steampowered.com/api/appdetails?appids=N` | no | **no** | image fields are only `header_image`, `capsule_image`, `capsule_imagev5`, `background`, `background_raw` (probe) |
| `api.steampowered.com/IStoreBrowseService/GetItems/v1?input_json={ids:[{appid}],context,data_request:{include_assets:true}}` | **no** (probe: HTTP 200 without one) | **yes, its hash** | `assets.community_icon` is a 40-hex hash (Hades `8a3fca36…9abc`). Several ids per call. An unknown id gives `success: 15` and no assets (probe, id 1). (Amended 2026-11-28, answers recorded for ids 1145360, 1 and 4000000001: an unknown id's item is `{item_type: 0, id: <the asked id>, success: 15, visible: false, name: "", appid: 0}`, so `appid` is 0 and only `id` names the asked app; the content type is `application/json; charset=UTF-8`.) It also gives `visible`, `name` and the hash-free file names (`header.jpg`, `library_600x900.jpg`, …). Not in the public Web API reference *(unverified whether Valve documents it)* |
| `IPlayerService/GetOwnedGames?include_appinfo=1` | **yes** | the hash (`img_icon_url`) | needs a key **and** a public profile of a given user. Not usable for arbitrary app ids (doc) |
| `ISteamApps/GetAppList` | — | no | names and ids only (doc) |
| appinfo (PICS: `common.icon`, `common.clienticon`) | Steam client protocol | the hash, and an `.ico` | needs a Steam client session (anonymous login through SteamKit). Not a web endpoint (secondary) |
| `{cdn}/steamcommunity/public/images/apps/<appid>/<hash>.jpg` on `cdn.cloudflare.steamstatic.com` and `cdn.akamai.steamstatic.com`; `shared.fastly.steamstatic.com/community_assets/images/apps/<appid>/<hash>.jpg` | no | **yes** | **32×32 baseline JPEG**, 1,192 bytes, `Cache-Control: public, max-age=315359989` (10 years, so content-addressed). The old `steamcommunity/public/…` path returns 404 on fastly (probe) |
| `shared.fastly.steamstatic.com/store_item_assets/steam/apps/<appid>/header.jpg`, `…/logo.png`, `…/library_600x900.jpg` | no | **no** | no hash is needed, but the images are not square: header 460×215, logo 640×360 RGBA, library 600×900 (probe) |

**Terms** (`steamcommunity.com/dev/apiterms`, doc):
- 100,000 calls a day per key.
- The key is personal and confidential.
- Steam data may be distributed "to end users for their personal use via your Application".
- The app must not appear endorsed by Valve.
- Images, caching and hot-linking are not mentioned.
- `GetItems` is called without a key, so these terms may not even be what governs it
  *(unverified)*.
- Read conservatively: fetch rarely, cache, never show Valve branding, never let a viewer
  hot-link.

**Steam's local cache** (secondary; nobody's installation was read for this, *Activity §14*):
- Older clients keep flat files in `<Steam>/appcache/librarycache/`: `<appid>_icon.jpg` (32×32),
  `<appid>_header.jpg`, `<appid>_library_600x900.jpg`, `<appid>_logo.png`,
  `<appid>_library_hero.jpg`. Community posts from 2017 to 2023 describe this.
- A January 2024 post reports new header file names for some games.
- Newer clients reportedly use one folder per app with hashed file names *(unverified)*.
- Valve documents none of it.
- Paths:
  - Linux: `~/.local/share/Steam`, `~/.steam/steam`, and Flatpak
    `~/.var/app/com.valvesoftware.Steam/.local/share/Steam`.
  - Windows: `SteamPath` from `HKCU\Software\Valve\Steam`, usually `C:\Program Files
    (x86)\Steam`. Windows also keeps shortcut icons as `<Steam>\steam\games\<hash>.ico`
    (secondary).

## 4. Approaches

**A. The server looks the icon up on Steam, keeps it, and serves it from its media host.
Recommended.**
1. The player's client adds the Steam app id to its activity.
2. When it validates the activity, the API looks the app id up in its own table.
3. On a miss it asks `GetItems` for `community_icon`, then fetches the 32×32 JPEG through the
   media proxy's guarded external fetch, re-encodes it, and stores it in the CDN bucket.
4. The published activity carries only the stored icon's hash. Viewers load
   `{media}/game-icons/steam/<hash>.webp`.
- Pros:
  - G2 holds. Steam sees one request per game per month from the server, never a viewer, and
    never a user id.
  - The icon is the one Steam itself uses for the game, the same picture Discord shows for
    Steam games.
  - One keyless endpoint and one CDN path, both probed.
  - Content-addressed and cached: an icon URL never changes and is served with
    `Cache-Control: public, max-age=31536000` (one year). (Amended 2026-11-28: earlier text said
    "immutable caching"; there is no `immutable` directive.)
  - Nobody can upload a picture.
- Cons:
  - `GetItems` is a store-front service and may not be documented. If Valve changes it, icons
    stop for new games. Stored ones keep working, and viewers see the glyph.
  - The source is 32×32, so the 32 px card is soft at 2× (§7.3).
  - A new kind of outbound fetch from the API: a fixed host allow-list, through existing guards.
  - The first validation of a never-seen game waits up to 1.5 s for Steam (§6.3).

**A2. As A, but the media proxy's signed `external/` route stands in for storage.** The API
signs `external/<sig>/https/shared.fastly.steamstatic.com/community_assets/…/<hash>.jpg` and puts
that URL in the activity.
- Pros: no table for blobs, no bucket writes, no new proxy path. The transform cache handles
  repeats.
- Cons:
  - Each transform-cache expiry makes a viewer's load fetch from Steam again. That load is timed
    by viewers, so Steam sees the instance's viewing pattern.
  - No NSFW gate at storing time.
  - The presence entry grows by about 200 bytes of URL.
  - The client would classify it as `external`, so `DecodeKind::Unsized` (4096) unless a special
    case is added.
  - The hash lookup is still needed.
- Kept as a cheaper first step if storing proves awkward. Not recommended.

**B. The player's client reads the icon from Steam's local cache and uploads it (or its hash).**
- Pros: no server-to-Steam traffic at all. It works offline, and possibly at a larger size if the
  newer cache keeps one.
- Cons:
  - The client could upload **any** picture and label it with any app id. Every player of that
    game would then show it to everyone. That needs first-writer-wins plus admin moderation, a
    re-encode, size caps, an NSFW scan and a purge tool.
  - It widens what detection reads on the player's machine (*Activity §12* keeps reads to
    process lists and manifests).
  - The cache layout is undocumented and reportedly changed (§3.3).
  - Uploading only the hash and letting the server fetch it is A with extra trust problems.
- **Rejected.** It would be a later fallback only if Steam's endpoints close.

**C. Crop a square out of a hash-free image** (`library_600x900.jpg` top-centre, or
`header.jpg` centre).
- Pros: no lookup, because the URL depends only on the app id (probed for `header.jpg`). The
  source is larger.
- Cons:
  - It is not an icon. A crop of key art is mostly cover art, which Charles ruled out, or a piece
    of a logo or of text.
  - It is unrecognisable at 16 px, and wrong for many games whose art puts the subject off-centre.
- **Rejected.** It could serve as a last-resort fallback when `community_icon` is missing. That
  is not in v1: the glyph is shown instead. **[our call]**

## 5. Wire format

### 5.1 Client → server

An optional `steam_app_id` is added to the entry, in Identify's `presence` and in op 3:

```json
"activities": [ { "type": 0, "name": "Hades", "started_at": 1795285800000, "steam_app_id": 1145360 } ]
```

- Sent only when **both** `Session::presence_activities` and `Session::game_icons` are true, and
  the broadcast game's key is `GameKey::Steam(id)`. Every other case leaves the key out, so the
  frame is byte for byte today's.
- An integer from 1 to 4,294,967,295. `GameKey::Steam` is never zero.
- Gateway (`parse_playing`): a valid `steam_app_id` is kept, so the input compare and the RPC see
  it. Anything else (wrong type, 0, out of range) **drops the key only**, and the activity stands
  without an icon. It is not cleared like a bad name, because an icon is decoration. **[our
  call]**
- A client-sent `icon` key is **always dropped**. Only the API may set it (§5.2).
- The API schema: `steam_app_id: z.number().int().min(1).max(4294967295).optional()`.
- The name is **not checked** against Steam's name for the id: users may rename, and Steam names
  are localised. A user can therefore pair any name with any Steam game's icon. The icon is a
  public store icon, it passes the NSFW gate (§6.2) if an NSFW endpoint is configured, and the
  admin can block any icon (§6.6).
  **[our call]**

### 5.2 Server → client

Every presence object's activity entry may carry `icon`:

```json
{ "type": 0, "name": "Hades", "started_at": 1795285800000, "icon": { "source": "steam", "hash": "3f9c0a7d12e4b8a6" } }
```

- `icon` appears only when the API found a stored icon at validation (§6.3).
- **The app id is not republished.** Viewers get only the stored icon's hash. **[our call]**
- `source` is `"steam"`. It names the media path's owner segment, so other sources can be added
  later without a new key.
- `hash` is 16 lowercase hex characters: the first 64 bits of the SHA-256 of the stored WebP.
  The namespace is global, so the avatars' 8-hex `md5[0..8]` would collide too soon.
- In the gateway, the API's response and `visible/3` are parsed by a new `parse_validated` that
  keeps `icon` (shape checked) and drops `steam_app_id`. `parse_input` stays the client-input
  parser.
- `merge`, `visible`, hiding and lifetime are unchanged, so G4 holds on the server too. No
  activity means no icon.

**Reading is lenient**, as for every other part of the activity (*Activity §5.1*):
- An `icon` that is not an object, has another `source`, or has a hash that is not exactly
  16 lowercase hex characters reads as "no icon".
- Unknown members are ignored.

### 5.3 The capability

- `features.game_icons: <bool>` in `/.well-known/fluxer`, next to `member_cosmetics`.
- `"game_icons"` in READY's `gateway_features`, removed through `disabled_gateway_features` when
  the admin switch is off for everyone (§6.5). **Amended 2026-11-28 (whole-branch reviews):** also when it is off for the
  session's own user: the session answer is per user, and a client must not send app ids the API
  then strips.
- `Session::game_icons: bool` is read and reset exactly as `member_cosmetics` is (§3.1).
- While it is false the client:
  - sends no `steam_app_id`;
  - makes no game-icon request (no `GET /game-icons/…`, no media load);
  - draws today's rows and cards unchanged.
- An `icon` that appears anyway is ignored, which keeps the goldens deterministic.

### 5.4 Privacy: what this reveals beyond the name

**This amends *Activity §9.4*.** "Only two things ever leave the machine" becomes three, for
Steam games on servers with `game_icons`: the name, the start, and the Steam app id.
**[Charles, 2026-11-28]** asked whether the app id may be sent to the server: "yes" (§11 D1).
*Activity* carries a dated note pointing here.

| Who | Learns, beyond the name and start |
|---|---|
| Viewers | that the game was detected through Steam (an icon instead of the glyph), and which store item it is (an icon hash, mappable to an app with effort). The name usually says as much |
| The instance (API, gateway memory) | the app id of what a user is playing, held per session in memory as the name is. **Never stored against the user**: the `game_icons` table has no user column, and logs carry the app id only in fetch jobs, never with a user id |
| Valve | that *some* client of this instance's host wanted app N's icon: once per app on a miss, then once every 30 days. No user, no time of play beyond "around then" |
| Nobody | anything while sharing is off, the game is hidden, the user is invisible, or streaming privacy is on. No activity is sent, so no app id is sent |

- Hand-added games never send anything new.
- A help sentence is added to the settings when the server has `game_icons` (§7.6).
- Client logs still name no app id (*Activity §9.4*). `Debug` of `Activity` prints
  `Activity(Playing, icon)` or `Activity(Playing)` and never the hash or the id.
- **Amended 2026-11-28 (whole-branch reviews):**
  - The own lookup (§6.7) is a `POST` with the id in the JSON body: an id in the path would have
    paired the caller's address with the game in every edge access log.
  - The own lookup's residual: any signed-in user can learn whether the instance stores an icon
    for an app id (roughly, whether someone on the instance played it), never who.
  - Gateway crash reports: `format_status/1` covers a process's state only, but a proc_lib crash
    report also prints the queued messages (a `session_activities` cast), the error_info (a
    `function_clause` stack carries the activity map) and the process dictionary, next to the pid
    that names the user. A primary logger filter installed at gateway start
    (`presence_crash_report_filter`, idempotent) runs `presence_activities:redact/1` over
    `messages`, `error_info` and `dictionary` of every proc_lib crash report, and over
    `last_message` and `reason` of gen_server terminate reports, before any handler formats them.
    It never throws (logger would remove it); an event it cannot read passes unchanged.
    `process_flag(sensitive, true)` is not used: it would also blank the stack traces needed to
    debug.

## 6. Server design (the fork)

### 6.1 Storage

This is a new table in `tools/dev/cassandra_target_schema.json`, applied additively at startup
(member cosmetics §3.1):

```
game_icons   PRIMARY KEY ((source), app_id)
  source text,           -- 'steam'
  app_id bigint,
  state text,            -- 'ok' | 'none' | 'failed' | 'blocked'
  hash text,             -- our 16-hex hash when 'ok'
  steam_icon text,       -- Steam's 40-hex community_icon, to notice a change
  checked_at timestamp,
  next_check_at timestamp,
  failures int,
  retired_hash text,     -- the previous blob after an icon change, deleted 7 days later
  retired_at timestamp
```

- **Key (amended 2026-11-28, for the plans):** `source` is the partition and `app_id` the
  clustering key, as `cosmetic_fonts` is `((scope), font_id)`. Production runs the Postgres
  key-value backend, which plans only equality on the partition key plus a clustering prefix:
  one row is a key read, and the admin list (§6.6) and the daily sweep are one partition read.
  `((source, app_id))` would have left the list with no plannable query.
- Blob: the CDN bucket at `game-icons/steam/<hash>` (no extension, as `nameplates/` is), written
  with `IStorageService.uploadObject` as `NameplateImageService.upload` does.
- In memory: an LRU of 10,000 rows per API process, held for 10 minutes. Most validations then
  cost no read. Another process may therefore answer an `ok` row for up to 10 minutes after an
  admin block (§6.6); the deleted blob makes viewers fall back to the glyph meanwhile.
- `retired_hash` / `retired_at`: a daily cron sweep of the partition deletes a retired blob once
  it is 7 days old (§6.3 lifetimes), through `AssetDeletionQueue`.
- **Amended 2026-11-28 (as built):** blobs are content-addressed and can be shared by rows, so a
  blob is deleted only through `AssetDeletionQueue`, which checks again when it runs that no row
  serves or still retires it. A blob a discarded fetch uploaded, or a retired blob displaced by a
  second change, is kept in a KV sorted set of candidates and queued by the sweep 7 days later if
  no row uses it. The sweep refreshes `ok` rows only (at most half the daily Steam budget) and
  deletes `none` and `failed` rows nobody has played for 90 days.
- **Amended 2026-11-28 (whole-branch reviews):** the daily sweep only cleans up (retired blobs, candidates, unused rows);
  refreshes moved to an hourly pass (§6.3). The asset deletion queue reads the partition once per
  run, not once per queued `game-icons/` key, and answers every icon key of the run from that set
  of hashes in use. The admin list reads the table in pages (§6.6).

### 6.2 Fetch: fixed hosts, fixed shapes (SSRF safety)

1. **Lookup.** `GET https://api.steampowered.com/IStoreBrowseService/GetItems/v1?input_json=…`
   via `unfurler.fetchExternal`.
   - `input_json` is built from the integer app id and constants (`language: english`,
     `country_code: US`, `include_assets: true`).
   - The answer is accepted only when all of these hold:
     - it is JSON of at most 64 KiB;
     - it has `store_items[0].appid` equal to the id and `success` equal to 1;
     - `visible` is true;
     - `assets.community_icon` matches `^[0-9a-f]{40}$`.
   - Anything else gives `none`, or `failed` for transport and 5xx errors.
   - **Amended 2026-11-28 (security review of the fetcher): `none` only for a well-formed
     answer.** `none` is kept for three answers: `success: 15` for the asked id (`unknown`), the
     item with `visible: false` (`invisible`), or no, a null or an empty `community_icon`
     (`no_icon`). Everything else is `failed`, retried with back-off, so a bad answer cannot pin
     `none` on an app: every non-200 status (all 4xx, not only 429), a non-JSON or wrong
     content-type body, broken JSON, an unexpected shape, an app id mismatch, any other `success`
     code (2, 16, 20, 84, …) and a malformed hash. Each cause has its own reason for the logs.
   - **Amended 2026-11-28 (whole-branch reviews):** Steam's real answer for an unknown id carries `appid: 0` (§3.3), so
     checking `appid` first made every unknown app `failed/app_mismatch`. The item is matched by
     `id` (the asked id; no such item is `app_mismatch`), `success: 15` is read first and is
     `none`, and `appid` must equal the asked id only on a `success: 1` item. The content type is
     read without its parameters (`; charset=UTF-8`). The test fixtures are the recorded answers,
     byte for byte.
2. **Image.** `https://shared.fastly.steamstatic.com/community_assets/images/apps/<appid>/<hash>.jpg`,
   built from the integer and the checked hash. **No URL from Steam's answer or from a client is
   ever fetched.** It goes through `mediaService.getMetadata({type: 'external', url, with_base64:
   true, nsfw: 'block'})`, so the media proxy's `public_net_policy` guards it, and so does its
   NSFW classifier if an NSFW endpoint is configured. (Amended 2026-11-28: with an endpoint
   configured but down, the scan fails, the image is not stored, and the fetch is `failed` and
   retried with the back-off; with none configured, images are not scanned.)
   - The answer is accepted only when all of these hold:
     - JPEG, PNG or WebP;
     - square;
     - between 16 and 256 px;
     - at most 64 KiB;
     - not animated.
3. **Host allow-list in the API**, as constants checked before each call: `api.steampowered.com`
   and `shared.fastly.steamstatic.com` over HTTPS. `cdn.akamai.steamstatic.com` with the old path
   is a constant fallback (probe: same bytes). Redirects are not followed: any 3xx is `failed`.
   - **Amended 2026-11-28: per-call lists and the proxy flag.** The lookup may only go to
     `api.steampowered.com`, and image requests only to the two image hosts; the allowed-host
     constant stays their union. The media proxy follows up to 5 redirects by default, so its
     internal metadata request gained `follow_redirects` (default true, unchanged for every
     other caller). Every image request sets it to `false`, so the proxy fails on the first 3xx
     (502, `metadata_external_redirect_refused`); the fetcher records `failed` and, as for any
     transport failure, may try the fallback host once. Image requests also pass a 5 s
     per-request timeout (`timeoutMs` in the media service's metadata options). The fetcher
     takes an `onRequest(kind)` callback, called before each outbound request, for the budgets.
   `fluxer_unfurl`'s `external_fetch.rs` already refuses non-HTTPS, ports and IP hosts, gives up
   after 4 s and caps bodies at 256 KiB of UTF-8 (source, 2026-11-28), under this design's 64 KiB.
4. **Re-encode** with `sharp`, which is already an API dependency:
   - lossless WebP, metadata stripped;
   - scaled down to at most 64×64 (no upscaling: the 32×32 source stays 32×32);
   - hashed, stored, and the row set to `ok`.

### 6.3 When it runs

The gateway's RPC is synchronous in the user's presence process (§3.2), so a fetch must be
bounded.

`PresenceActivitiesValidator.validate` does this for an activity with `steam_app_id`:
1. If the switch is off for this user (§6.5), drop the id and return no `icon`.
2. On an LRU or table hit:
   - `ok` adds `icon`;
   - `none`, `blocked`, or `failed` before its retry time add nothing.
   - If `next_check_at` has passed, a background refresh is queued and the current value is
     still answered.
3. On a miss, it starts the fetch as a **single flight per app id** (KV lock
   `game_icon:steam:<id>`, 30 s) and **waits at most 1.5 s**.
   - Done in time: it answers with `icon`.
   - Not done: it answers without `icon`, and the fetch finishes in the background.
   - The icon then shows from that user's next activity change or reconnect, and at once for
     everyone else who starts the game later. **[our call]** Republishing running presences when
     a slow fetch ends is a follow-up: it needs an API-to-gateway call per playing user.
4. The name check and moderation are unchanged. A refused name still clears the whole activity.

Lifetimes **[our call]**:

| State | Re-checked after | Notes |
|---|---|---|
| `ok` | 30 days | if Steam's `community_icon` changed, the new icon is stored under its new hash, and the old blob is deleted 7 days later |
| `none` | 7 days | no such app, not visible, or no `community_icon` |
| `failed` | 1 h, doubling to 24 h (`failures`) | transport, 5xx, or a bad image. Viewers see the glyph meanwhile |
| `blocked` | never | set by the admin (§6.6) |

Rate limits **[our call]**:
- **Per user:** at most 20 uncached app ids per hour start a fetch. Past that, the activity is
  published without an icon and no fetch starts, so a client cannot make the server crawl Steam.
  This is a constant, like `MAX_INSTANCE_FONTS`.
- **Per instance:** a token bucket of 30 Steam requests a minute and 3,000 a day, counting both
  calls. When it is empty, the row becomes `failed` with a short retry.
- **Amended 2026-11-28 (as built):** the instance windows are fixed (clock minute, UTC day), not a
  token bucket. A first fetch of a never-seen app may use at most two thirds of each window (20 a
  minute, 2,000 a day); refreshes may use all of it, so new games cannot starve the refreshes of
  icons people already see. The per-user hour is sliding.
- **Amended 2026-11-28 (whole-branch reviews):**
  - A validation that finds a due `none` or `failed` row queues its refresh only if the player's
    own fetch budget allows it (taken in the API process; the job carries no user id), and the
    worker charges refreshes of non-`ok` rows to the first-fetch share. So an account cycling games
    it played long ago can pass neither its hour nor the third kept for refreshing stored icons.
    Due `ok` rows are queued whoever plays them, as before.
  - Refreshes of `ok` rows nobody plays come from an hourly pass, not the daily sweep. The worker
    implements `runAt` by NAK with a delay, and a delayed message keeps counting against its
    lane's `maxAckPending` (100 on `batch`), so the old "up to 500 jobs spaced with `runAt`" could
    stall the lane. The pass (`refreshDueGameIcons`, minute 40 of each hour) queues at most 10
    jobs, most overdue first, to run at once, never with `runAt`. 10 is the third of each
    minute's Steam budget first fetches may not use (30 − 20): a typical refresh is one lookup,
    so a pass never refuses a first fetch; if every icon changed (three requests each) it is one
    minute's budget; a day is at most 240 refreshes and 720 requests. The pass reads the table in
    pages.
  - First-play timing: on a cold connection the 1.5 s budget is often missed, so viewers see the
    glyph for that session of a game's first player; later players get the icon at once. The
    deploy notes say to watch `duration_ms` in the fetch logs for the first days.

### 6.4 Media proxy

- `"game-icons"` is added to `parse_standard_asset_path`, with a new `AssetKind::GameIcon`.
- The owner key is `steam`, from an allow-list of sources. `valid_asset_owner_key` accepts only
  a snowflake for every prefix but `branding`, so `game-icons` gets its own arm (checked
  2026-11-28).
- The file name is `<16 hex>.webp`. `parse_asset_filename` accepts it (ASCII alphanumerics) and
  `AssetHash::parse` leaves a name without `a_` as it is (checked 2026-11-28). The prefix
  additionally requires exactly 16 lowercase hex characters.
- `dims_for(GameIcon) = {min: 16, max: 64}`. `?size=` resizes downwards only. Without `size`
  the stored file is served as it is, as for `Nameplate` (`stored/mod.rs`).
- Cached as other hashed assets are: `Cache-Control: public, max-age=31536000` (amended
  2026-11-28: earlier text said "immutable caching"; there is no `immutable` directive). Public to
  anyone who has the URL, like emoji.
- Unknown hash → 404.

### 6.5 Admin switch

- A new limit key `feature_game_icons`:
  - scope `user`;
  - category with the cosmetics keys;
  - default **1** in both stock and restricted;
  - listed on the admin limits page from its metadata.
- 0 for a user strips `steam_app_id` at validation, so their activities carry no icon.
- `gameIconsAvailable()` is `memberCosmeticsAvailable()`'s twin. It feeds `features.game_icons`
  and `disabled_gateway_features`. **Amended 2026-11-28 (whole-branch reviews):** `disabled_gateway_features` also lists
  `game_icons` when the session's own user has the key at 0 (§5.3).
- With 0 for everyone:
  - the instance stops advertising the capability;
  - it makes **no Steam request at all**;
  - clients stop sending app ids at their next connection.
- Turning the switch off does not touch activities already stored per session. They keep their
  `icon` until that session's next activity change (minutes to hours). Accepted, as the
  cosmetics switch accepts it.
- An instance config `game_icons_upstream` (default on) lets the admin keep serving stored icons
  while fetching nothing new. It is optional, and the plan may fold it into the limit. **[our
  call]** The server plan folds it: v1 has no such config, and the limit at 0 for everyone is
  the "fetch nothing" switch. It stays a follow-up (§12).

### 6.6 Admin routes

- `GET /admin/game-icons?source=steam&state=` lists the table.
- `DELETE /admin/game-icons/steam/{app_id}` sets the row `blocked` and deletes the blob. It uses
  ACL `asset:purge` and `recordAdminWrite`. The list uses `recordAdminRead`, as the cosmetics
  admin routes do.
- The blob and its CDN copy go through `AssetDeletionQueue.queueDeletion({s3Key, cdnUrl, …})`.
- Activities validated later carry no icon. A viewer that has not loaded the icon yet gets a 404
  and draws the glyph. A client that already holds it in its own cache keeps showing it until
  that activity changes (amended 2026-11-28: the URL is immutable, so a purge cannot reach a
  viewer's disk cache).
- Routes only in v1. A panel page in `fluxer_admin` (fork-built since cosmetics) is a follow-up.
- **Amended 2026-11-28 (as built):**
  - The block and the unblock run under the app's single-flight lock: a running fetch finishes
    first and the block then wins; if the lock does not free within 35 s the route answers 503
    with `Retry-After: 5`. The block creates a `blocked` row for an app never looked up.
  - `DELETE /admin/game-icons/steam/{app_id}` answers 200 with the blocked row.
  - New: `POST /admin/game-icons/steam/{app_id}/unblock` (`asset:purge`, audited), so a mistaken
    block is not permanent. It deletes the blocked row, and the next validation fetches the app
    as new. It answers `{unblocked: boolean}`.
  - The blob deletion keeps a picture another app's row still uses (see §6.1).
- **Amended 2026-11-28 (whole-branch reviews):**
  - The list takes `limit` (1–5,000, default 1,000) and `after` (an app id cursor: the last row's
    `app_id`) and reads the table in pages of `limit` rows; with a state, pages are read until
    `limit` rows match or the table ends. A page shorter than `limit` is the last.
  - The block's audit entry records `previous_hash`: the hash the row served until the block, or
    `null` (the string, as audit metadata is text) when it served none.
  - A blocked picture another app's row shares stays stored and served for that app until it is
    blocked too.

### 6.7 The own client's lookup

A user never receives their own presence, so the own member row and own profile card cannot learn
their own icon from it.

- `GET /game-icons/steam/{app_id}` → `{icon: {source, hash} | null}`. **Amended 2026-11-28 (whole-branch reviews):** it is
  `POST /game-icons/steam/lookup` with the JSON body `{"app_id": <integer 1..4294967295>}` (a JSON
  integer only: a string or a float is 400), so the id stays out of access logs (§5.4). Same
  auth, the 404 gate answers before the body is read, same rate limit and answers. The admin
  routes keep the id in the path: admin actions are audited anyway.
- It answers from the table and LRU only, and never starts a fetch: the user's own validation
  already did that.
- Rate limit: 30 a minute per user.
- 404 when `feature_game_icons` is 0 for the caller.
- The client calls it only for its own broadcast Steam game, only with `game_icons` set, and at
  most once per app id per run plus once after 10 s if the answer was null. That second call
  covers the 1.5 s race.

## 7. Client design (Flaxative)

### 7.1 Protocol and store

- `fluxer-proto`:
  - `Activity` gains `steam_app_id: Option<NonZeroU32>` (the client plan's choice; zero is never
    an app id), written only, and left out when `None`.
  - It gains `icon: Option<GameIcon>`, read only and lenient (§5.2), where `GameIcon { source:
    IconSource::Steam, hash: IconHash }` and `IconHash` is a checked `[u8; 8]`.
  - `WellKnown::game_icons()` and `ReadyPayload::game_icons()`.
  - New fixtures:
    - a presence with `icon`;
    - one with a bad `icon`;
    - one with an unknown `source`;
    - an op 3 frame with `steam_app_id`;
    - discovery and READY with the flag.
- `fluxer-core`:
  - `Session::game_icons`.
  - `games::rules::broadcast` sets the `Activity`'s `steam_app_id` under the rule of §5.1, from
    the broadcast game's `GameKey`, so the op 3 frame (`presence::frame()`, which sends the
    paced broadcast) and the own view read the same value. Changing it counts as a frame change
    under the existing pacing (*Activity §5.2*). (Amended 2026-11-28: the frame only serialises
    what `broadcast` decided, so the rule lives there.)
  - `ActivityView` gains `icon: Option<GameIcon>` from `activity_of`.
  - The own view gets it from a new `games::icons` map: `AppId → Lookup(Pending | Icon | None)`,
    filled by `ApiRequest::OwnGameIcon` (the client's API effect) for §6.7 and emptied on logout.
  - `media_urls::game_icon(endpoints, &GameIcon, size) -> Option<Url>` builds
    `{media}/game-icons/steam/{hash}.webp?size={size}`.

### 7.2 Fetch, cache and decode caps

- Loaded **restricted**, with a new `RestrictedKind::GameIcon`:
  - `MediaHttp::allows` is checked first;
  - the media-host-only redirect policy applies;
  - the body is capped at `GAME_ICON_MAX_BYTES` = 64 KiB while it streams;
  - WebP only;
  - the header must be square and at most `GAME_ICON_MAX_EDGE` = 64 px, checked before any
    pixel;
  - only the first frame is decoded;
  - the disk key prefix is `r:game-icon:`.
- A 404 or a transport error is retried by the normal rule, which covers the background-fetch
  race. A refusal is final for the run.
- New `DecodeKind::GameIcon` with `max_edge` 64, and `of_url` maps `"game-icons"` to it. Without
  it, an ordinary load of such a URL would be `Unsized` (4096).
- Memory: 32×32 or 64×64 RGBA is 4 to 16 KiB per icon, deduplicated by URL. Rows near the
  viewport ask (`visible_rows`), as banners do.

### 7.3 Sizes and look

The Discord reference *(unverified: from memory of its UI, no screenshot taken)*:
- its member list shows a small square activity icon in the row;
- its profile popout shows the app's square icon with rounded corners, at roughly 40 to 60 px,
  left of the name and time.

Ours, with sizes in logical px **[our call]** for the row. For the card, **[Charles,
2026-11-28]** "take whatever fits well", so its size is **[orchestrator]**: 32 px at 100 %, the
source's own size. The card's line is a 32 px tile beside a column of two 13 px lines (name,
time), which is 32 px tall too, so the tile fills the line exactly. Nothing larger is drawn: a
32×32 source drawn at 40 px would be visibly soft at 1×.

| Place | Icon | Asks the proxy for | Layout change |
|---|---|---|---|
| Member list game block | **16×16**, radius 4, before the game's name on its 18 px line, 6 px gap | `size=32` | the name loses 22 px of width (its ellipsis, `status_popout::ellipsize` at `GAME_SIZE`, is measured with it). **Line heights and `game_row_height` are unchanged**, so viewport maths stays the same. The clock line keeps its green controller, which marks "live" |
| Profile popout and modal card | **32×32**, radius 6, left of a column of name (13 px) and time | `size=64` (the proxy answers 32 for Steam icons, so the icon is drawn 2× soft on HiDPI) | the card's row becomes about 32 px high instead of about 18 px. The title stays above |

- **Placeholder glyph:** a square of the same size and radius filled with `background_tertiary`,
  with `GameController` centred at 10 px (row) or 18 px (card) in `text_tertiary`. It is used
  for:
  - hand-added games (`Source::Added`);
  - Steam games without `icon`;
  - while the image loads;
  - after a failure.
- **Only with `game_icons`.** Without it, the slot is not drawn and today's layout stays
  pixel-identical.
- **Light/Dark:** the icon is drawn as is, with a 1 px inner border in `border_color` at 40 %
  alpha (amended 2026-11-28: the theme has no `border_subtle` token), so a white or black icon keeps its edge on either theme. The glyph tile's tokens exist in
  both themes.
- **Accessibility:** the icon and glyph have no text of their own, because the game's name is
  next to them. Tooltips are unchanged. The member row's accessible label stays "Playing Hades".
- Offline members carry no activity, so no opacity rule is needed. Streaming privacy hides the
  activity and so the icon (G4).

**Amended 2026-11-28 (#1523):** the sizes of this section are replaced by §7.7: a 40 px tile at
the member list game block's right end and a 64 px tile in the card, showing the cover picture,
else the icon enlarged, else the glyph.

### 7.4 Places not changed

These keep the controller glyph and today's goldens. **[Charles, 2026-11-28]** "not sure about
this, lets get back to that later": out of scope for v1, a follow-up to raise with him after v1
ships (§11 D3):
- the DM list, friends list, sidebar voice rows and call tiles;
- the own user-area line and its menu.

**Amended 2026-11-29 (§7.9):** the sidebar voice rows now draw the game's picture (an 18 px
circle at the row's end, in place of the game's name); the rest of this list is unchanged.

### 7.5 Goldens

- **Unchanged:** all 27 `ACTIVITY_SCREENS`, because the devserver's default scenarios do not
  advertise `game_icons`.
- **New**, at Dark plus the Light variants marked:
  - `activity_member_block_icon`, `light_activity_member_block_icon`;
  - `activity_member_block_icon_glyph` (an added game);
  - `activity_member_block_icon_with_status`;
  - `activity_member_block_icon_long_name`;
  - `activity_profile_card_icon`, `light_activity_profile_card_icon`;
  - `activity_profile_card_icon_glyph`;
  - `activity_profile_modal_icon`;
  - `settings_game_activity_icons` (§7.6).
- The icons in goldens are made-up fixture art (a coloured square with a letter), never Steam's.

### 7.6 Settings text

When `game_icons` is true, the help of "Show what I'm playing to others" becomes: "Others see
'Playing <game>' and since when. For Steam games, Flaxative also tells the server which Steam game
it is, so its icon can be shown. Nothing else is sent." Nothing else changes, and there is no new
switch. **[orchestrator]**

### 7.7 Addendum 2026-11-28: the larger picture from Steam's cover (#1523)

The client half of issue #1523 (`charles/fluxer-native`), whose contract is authoritative. The
server half stores the picture; this section is what Flaxative does with it.

**Wire.** The activity's `icon` (and the own lookup's answer, §6.7) may carry an optional
`cover`: `{"source": "steam", "hash": "<16 hex>", "cover": "<16 hex>"}`. It is read as the
hash is (`GameIcon::cover`, `IconHash::parse`): a malformed `cover` is dropped and the icon
stays. The client never writes it (it sends what it sent before). `Debug` prints
`GameIcon(Steam, cover)`, never a hash.

**Picture.** `<media>/game-icons/steam/<cover>.webp?size=128` (`media_urls::game_cover`), a
128×128 WebP; `size` is clamped to the proxy's 16..128. It is asked for at **one size, 128,
everywhere** (amended after review): the row's 40 px tile draws it minified, the card's 64 px
tile at 2×, and each game's cover is one download and one cache entry, so a card opened from
a row shows it at once. It is loaded restricted as the icon is, as `RestrictedKind::GameCover`
(the account's media host only, the body cap, WebP, square). `DecodeKind::GameIcon` /
`GAME_ICON_MAX_EDGE` allow 128 px (they allowed 64). The body cap (`GAME_ICON_MAX_BYTES`, for
icons and covers) is **128 KiB** (it was 64 KiB): a 128×128 picture is 64 KiB of RGBA pixels and
its WebP normally a few KiB to 40 KiB, but an encode that carries metadata could cross 64 KiB.
A picture over the cap is refused and the tile shows the icon. A cover the media host answers
**404** for is final for the run (`CoverMissing`): a half-deployed server that names covers it
does not serve is not asked again, and the tile shows the icon at once. An icon's 404 stays a
plain failure (the race of a first play, §6.7), and every other failure keeps the ordinary
retry rule.

**Drawing** (`widgets::game_icon`):

| Place | Tile | Asks for |
|---|---|---|
| Member list game block (**superseded by §7.8**, 2026-11-29: the Activity cards carry the picture, the row none) | **40 px, radius 6, at the block's right end**, 8 px from the block's lines and vertically centred on them (`member_list::GAME_ICON_ROOM` = 48). It replaces the 16 px tile before the name. The name and the clock end before it; the name's ellipsis is measured with that room (`game_name_room`). A block shorter than 40 px (one line: 18 px; two lines: 34 px) grows to 40 px and the row with it, no more (`game_block_height`, used by `game_row_height`, `row_height` and `visible_rows`) | cover `size=128`; icon `size=64` |
| Profile popout and modal card | **64 px, radius 8**, 12 px left of the name over the time (two 16 px lines, centred on the tile) | cover `size=128`; icon `size=64` |
| Member list Activity card (§7.8) | **48 px, radius 6** (`GameIconSize::Activity`, as tall as the card's three lines), 12 px from the card's right end | cover `size=128`; icon `size=64` |

- Which picture: the cover when the activity has one and it has loaded; while it loads, the
  glyph tile (the same size from the first frame); once it failed or was refused, the icon
  (asked for only then, and at once: the shell asks for the screen's images again when a
  game picture's load fails), else the glyph. Without a cover (an older server), the 32 px
  icon at its largest size, drawn enlarged with linear filtering. The glyph is 22 px (row),
  34 px (profile card) or 26 px (Activity card).
- Unchanged: the 1 px inner border, the fade of offline rows, the restricted path, no log or
  `Debug` naming a hash or URL, and the DM and friends rows (`status_popout::row_game_icon`,
  16 px).
- A server without game icons: no slot, no tile, no reserved room: today's rows and cards.

**Accepted behaviours** (the orchestrator's review, 2026-11-28):
- While a cover that failed is retried, the icon already shown stays rather than going back
  to the glyph (nothing flickers).
- If the icon is already loaded (it was shown before, or the cover failed once), the first
  load of the cover shows the icon, then the cover.
- The clock line has no controller of its own when a tile is shown (one controller per
  block, as for the 16 px tile).
- The banner's scrim covers the block's text only, not the tile at its right end.

**Devserver.** `game_icons` publishes a cover for "Example Quest" (1000001, served from
`fixtures/game-icons/q-cover.webp`), none for "Example Racer" (1000002), and for the new
"Example Glider" (1000009, linus) a cover whose file always answers 500.

**Tests and goldens.** `tests/member_list_game_icons.rs` (tile at the right end and centred,
the room the name leaves, row heights, cover preferred, the fallback order, the old server,
the restricted host), `tests/game_cover_shell.rs` (the shell asks for the icon as soon as the
cover failed or was refused), `tests/profile_game_icons.rs` (64 px card, `size=128`),
`fluxer-proto/tests/game_icons.rs` (lenient `cover`), `fluxer-platform/tests/
restricted_game_icons.rs` (128 px, 129 refused; 128 KiB taken, one byte more cut off; a
cover's 404 final, an icon's not), `apps/fluxer/tests/game_icons_acceptance.rs`;
scenes `activity_member_block_cover`, `activity_member_block_cover_failed`,
`activity_profile_card_cover` (and Light), and every scene of `GAME_ICON_SCREENS` redrawn.

### 7.8 Addendum 2026-11-29: the Activity section (Charles)

Amended 2026-12-06: see the member list ranges spec §5.2 and §5.5.

**[Charles, 2026-11-29]**, with a screenshot of one of Discord's activity cards: "This is what
it looks like on discord -- however, that's the 'Activity' part of the sidebar which appears to
sit above the user list (separate). Maybe we should do that? The users should only show a
controller and what they're currently playing (no time) and only in the activity bar, it
should look like discord". This supersedes the member row's tile of §7.7 (and the row's clock
of #1413). The calls below marked **[orchestrator]** are not Charles's and are his to change.

**The section** (`member_list::activity_section`):
- At the top of the member list, above the role groups, scrolling with them: the list's first
  content, not pinned. **[orchestrator]**
- A header in the group headers' style: "Activity — N", N being every member of this list who
  plays (the same N as "Show all (N)"). Absent when nobody in the list plays.
  **[orchestrator]**
- One card per member playing the game their row shows (`status_popout::activity`, so
  whatever hides the row's game hides the card: the own game while it is not broadcast,
  "Stop showing games", "Don't show <game>", invisible, streaming privacy). Members of this
  channel's list only, as loaded; a member in several groups has one card.
- Order: the latest start first; members without a clock last, then by name (then by id).
  **[orchestrator]** At most 3 cards; with more players a text button under the third, "Show
  all (N)", shows every card and becomes "Show less". The state is per window
  (`member_list::State::activity_expanded`), not persisted, kept across channels as the
  list's scroll offset is. **[orchestrator]**

**The card** (`member_list::activity_card`), all **[orchestrator]**:
- A panel one step from the list (`background-secondary-alt`: lighter in the dark themes, a
  little darker in Light; `background-secondary-lighter`, the literal "one step lighter", is
  the list's own colour in Coal, where the card would not show), radius 8, 12 px
  padding at the left and right and 6 px above and below (**[Charles]** 2026-11-29: "too
  much padding around (top/bottom)"; 12 px all round before), **60 px tall**: the three
  lines (48 px) and the padding above and below (76 px with a 64 px picture before, 88 px
  before that), 8 px between cards, the list's width less its side padding (248 px).
  **[Charles]** 2026-11-29, on the 76 px card: "You've made the icon bigger but there's
  still a decent amount of wasted space around the nickname and the game name and timer. I
  meant we should make the bar smaller, not icon bigger. I think I would prefer tighter text
  with the icon scaled to whatever space it has." So the text decides the card's height and
  the picture fits it (`CARD_TEXT_HEIGHT`, `CARD_HEIGHT` = it + 2 × 6).
- Left, three lines stacked tight, nothing between them, each as tall as its letters need
  (ascenders to descenders): the member's 16 px avatar (still), 6 px, and their name (14 px
  medium, `text-chat`, the row name's colour; one line with an ellipsis) on **16 px**; the
  game's name (16 px, the row name's size, semibold, `text-primary`, one line with an
  ellipsis, the whole name in a tooltip when cut) on **18 px**; a 14 px controller glyph and
  the running clock (13 px monospace), both in `status-online` as the clock of #1413, ticking
  as it did, on **14 px**; without a start, the glyph alone. Accents over capitals (`É`,
  `Å`) reach 1 to 2 px above their line: the lines are not clipped (they are already cut to
  their width), so an accent is drawn in the card's padding or over the line above, not cut;
  lines tall enough for them (20 px each) would bring the slack back.
- No name banner and no cosmetic name font on the card: the card is the game's, and the
  font's check (`LoadedFonts::font_for_name`) belongs to the row's own size.
- Right: the game's picture, a square **as tall as the three lines, 48 px, radius 6**
  (`GameIconSize::Activity`, whose side is `member_list::CARD_TEXT_HEIGHT`, so the two cannot
  drift apart; a 26 px glyph), its top the first line's and its bottom the last line's,
  12 px from the card's right end, the text ending 12 px before it. It is asked for as the
  profile card's (cover `size=128`, icon `size=64`: one URL per game for both). The
  picture rules of §7.7 are unchanged (cover, else the icon enlarged, else the glyph; the
  restricted loader; one request per URL). On a server without game icons the card draws the
  glyph tile (the row has no tile to drop, so the card keeps its shape).
- A card behaves as the member's row: a left click opens their profile anchored to the card,
  a right press their user menu; the pointer over it highlights it
  (`background-modifier-hover` over the panel, `Hovered::ActivityCard`). The rows have no
  keyboard focus, and neither have the cards.

**The member rows**: a member who plays has one line more under the name (and under the
custom status's line, if any): a 12 px controller glyph and the game's name, in the custom
status line's size (11 px on 14 px) and muted colour, ellipsised (tooltip when cut). No clock,
no picture, no other height: a row with a game is as tall as a row with a custom status
(42 px; 56 px with both). The 40 px tile of #1523, the clock line and the 16 px tile before
the name (before #1523) are gone. Rows without a game are unchanged. Over a member's banner
the game's line has the custom status line's contrast (it is drawn the same way): 2.91:1 in
Dark and 1.99:1 in Light over the worst banner, where the #1413 game name had 4.95:1 and
6.25:1 (`tests/member_list_banners.rs`).

**Bookkeeping.** The section's height (`activity_height`: the header, the cards, the gaps, the
button) is part of `list_height` and of `visible_rows`; `visible_cards` finds the cards
within the viewport ± one screen, and only those ask for their pictures
(`media::game_pictures_wanted` through `media::near_cards`) and avatars. The cards with a
clock come first, so the first card has one whenever any member's would; the once-a-second
redraw (`member_list::clock_shown`) keeps its rule (the list shown in a window on screen and
a player with a start in it). 500 players draw 3 cards unless expanded; expanded, only the
cards near the viewport ask for pictures; identical games share one URL.

**Unchanged.** The profile popout's and modal's card (64 px), the DM and friends rows, the
voice rows, the restricted image path and the logging rules: `GameBlock`'s `Debug` names no
game and no URL.

**Tests and goldens.** `tests/member_list_activity.rs` (replaces `member_list_game_icons.rs`);
`tests/member_list_viewport.rs`, `tests/activity_lines.rs` and `tests/member_list_banners.rs`
updated; scenes `activity_section_one_card`, `activity_section_mixed` (and Light),
`activity_section_four_collapsed`, `activity_section_four_expanded`
(`ACTIVITY_SECTION_SCREENS`), and every member list scene with a player redrawn.

### 7.9 Addendum 2026-11-29: the voice rows' game icon (Charles)

**[Charles, 2026-11-29]**, with a Discord screenshot of a voice channel's member rows: "in a
voice channel, instead of having the name of the game show, we should only show the icon like
on discord". This settles D3 (§11) for the sidebar voice rows only.

**The row.** A participant who plays has no second line any more: the row is as tall as any
other (the Game activity spec §9.1 line under the name is gone). At the row's right end, left
of the state icons (camera, muted, deafened, LIVE; their order and place unchanged), the row's
6 px gap before them, is the game's tile at `GameIconSize::VoiceRow`: an **18 px circle**
(radius 9), vertically centred on the row, with the 1 px inner border of §7.3
(`border_color` at 40 %; it still reads at 18 px and keeps a white or black icon's edge). The
inline sound emoji, when there is one, stays right after the name. The game's name is the
tile's tooltip (the app's tooltip widget, its usual delay). A grouped user (several devices)
has the tile on the group's row; the device rows have none.

**The picture** at this size: the game's **icon first** (the 32 px Steam icon is made for
small sizes; asked for at `ICON_REQUEST`, the same URL as the other places), else the cover
(the same `COVER_REQUEST` URL, asked for only once the icon failed or was refused), else the
**bare controller glyph** (16 px, as the DM and friends rows' controller) in the muted colour
(`text_primary_muted`), with no tile under it: a tinted 18 px disc around a 12 px glyph read
as a smudge. On a server without game icons the tile is that glyph, with the same tooltip
(`GameIconSlot::{wanted_kinds_at, shown_at}`, `GameIconSize::icon_first`).

**Narrow sidebars.** The name gives way first (cut with an ellipsis); the tile never overlaps
the state icons. When the name would keep less than 40 px (`MIN_NAME_ROOM`), the tile is the
first thing dropped (not laid out, not drawn, no events, so it asks for nothing). With all
four state icons (camera, muted, deafened, LIVE) that happens below a ~244 px sidebar (the
default is 320, the narrowest 200); with two icons it fits at 200.

**Loading.** Through the restricted path as everywhere (`RestrictedKind::GameIcon` /
`GameCover`). A sensor on each tile (`iced::widget::sensor`, 720 px ahead) says when it comes
near the sidebar's viewport (`Message::VoiceGameInView`, kept in
`voice_participants::State`), and `media::game_pictures_wanted` adds those rows' pictures,
each URL once and shared with the member list's and the profile card's, for rows still drawn
(the open guild, the category expanded, the user in the channel and playing).

**Unchanged.** The voice channel's own row, the collapsed category's and channel's avatar
stacks (they never showed the game), the call view tiles (their plate keeps the game's line),
the member list (its Activity section and the rows' one game line), DM and friends rows, the
own user-area line, and the activity privacy rules (whatever hides the game from others hides
the tile: the tile reads the same `status_popout::activity`).

**Tests and goldens.** `tests/voice_row_game.rs` (row height, no game text, the tile's 18 × 18
rectangle left of the icons and centred, the picture order, the tooltip, the viewport and
once-per-game requests, the many-icons rule), `tests/activity_lines.rs`
(`voice_row_height_unchanged_without_activity`, now equal heights;
`voice_row_tile_follows_the_activity_settings`). `activity_voice_rows` redrawn; new scene
`activity_voice_rows_icon` (`VOICE_ROW_GAME_SCREENS`). An 18 px tile is under the goldens'
0.5 % tolerance, so the behaviour tests carry it.

### 7.10 Addendum 2026-12-02: the Activity section by game (Charles, #1536)

**[Charles, 2026-12-02]** "On the activity part of the user list, maybe we could group people
per game instead? Like if the users are all playing the same game, have a single card that
shows all the people (and their timer) as a list of name?" This amends the section and the
card of §7.8. The calls marked **[orchestrator]** are the orchestrator's reading of the
request, those marked **[builder]** the implementing agent's; all are Charles's to change.

**The same game** (`fluxer_core::games::groups`, **[orchestrator]**, keyed by the builder):
the strongest identity a viewer has. Another user's Steam app id never reaches a viewer
(§5.2), so two players play the same game when their activities carry the same stored icon
(`PlayKey::Icon`: its source and hash; two names the server stores one icon for are one
game); without an icon (an added game, a server without game icons, an icon not looked up
yet), the exact name (`PlayKey::Name`). **[builder]** A player without an icon whose game's
name is exactly that of one icon group joins it (the own game before its lookup answered);
when two icon groups share that name, the player keeps a group of the name. `PlayKey`'s
`Debug` names neither the game nor the hash.

**Order.** Inside a card, the longest playing first (the earliest start), those without a
start last, then by member name, then by id **[orchestrator]**. The cards: the most players
first **[orchestrator]**; among as many, the card whose first player started **most
recently** first and those without a start last, then by that player's name and id
**[builder]**: the orchestrator's "then by the earliest start time" leaves the direction
open, and this one keeps a section of one-player cards in the order of §7.8, so its goldens
did not change. Independent of the order the members are given in; each member once.

**The section.** "Activity — N" still counts players. At most 3 **cards** until "Show all
(N)", N now the number of cards (games), not of players **[builder]**.

**A game of one player** keeps the card of §7.8 exactly (`member_list::activity_card`; the
§7.8 goldens are unchanged).

**A game of several players** (`member_list::game_card`):
- The single card's panel, radius, padding (12 px at the sides, 6 px above and below) and
  picture (48 px, radius 6, 12 px from the right end, its top level with the first line's).
  The card is not a target and has no highlight; hovering the game's line does nothing.
- Left of the picture **[builder]**: the game's name (16 px semibold on 18 px, as the single
  card's second line; the name of the card's first player, cut with an ellipsis, the whole
  name in a tooltip), then one row per player, each **18 px** tall (`GROUP_ROW_HEIGHT`):
  the 16 px avatar (still), 6 px, the name (14 px medium, `text-chat`, centred on the row,
  cut with an ellipsis before the clock, tooltip when cut), and 8 px before the player's own
  clock (13 px monospace, `status-online`, so the digits and the colons of the rows line
  up), right-aligned at the column's end; no clock without a start, and no controller glyph
  (the green clock says it). The rows stay in the column left of the picture, which is
  narrower than the card (164 px of 248) but keeps every clock in one column.
- Height (`card_height`): the game's line and the rows, at least the picture's 48 px, and
  6 px above and below: 66 px for two players, 84 for three, 156 for six or more collapsed.
- Past **6** players **[orchestrator]**: six rows and a row "+N more" (13 px medium, muted,
  where the names start); pressing it lists every player of that game and the row becomes
  "Show less" **[builder]**. Per game and per window (`State::set_game_expanded`), not
  persisted, at most 32 games remembered (the oldest forgotten first) **[builder]**.
- A row behaves as the member's row: a click opens their profile anchored to the row, a
  right press their user menu, the pointer over it highlights the row
  (`background-modifier-hover`, radius 4; `Hovered::ActivityCard` of that member).
- The clocks are computed as the list is drawn, on the one shared once-a-second redraw of
  §7.8 (`clock_shown`); a row has no timer of its own.
- A player who stops playing leaves the card; a card left with one player becomes the card
  of §7.8, and the section changes by the height difference only (66 to 60 px).

**Bounds.** Width never changes: every name and the game are cut to the column. Hundreds of
players in one game draw six rows until expanded; expanded, only the rows within the
viewport ± one screen ask for their avatars (`near_card_members`), and the card's first
player always (its picture). Grouping is linear in the players (a hash map), tested with
2 000 players of 10 000-character names.

**Other activity kinds.** The section only ever showed playing activities (type 0); a
listening entry (type 2, the devserver's "Example Song") has no card, as before.

**Tests and goldens.** `fluxer-core/tests/games_groups.rs` (the key, the merge of a player
without an icon, ambiguity, order and ties, input-order independence, leaving, 2 000
players); `fluxer-ui/tests/member_list_activity_groups.rs` (one card with a row per player,
row heights and positions, the clocks right-aligned and monospace, a long name cut before
the clock, a long game cut before the picture, "+N more" and "Show less" per game, the
bounded expanded set, click, menu and hover targets per row and none on the game's line or
picture, a player leaving, 400 players, one picture per game);
`tests/member_list_activity.rs` and `tests/member_list_viewport.rs` adjusted so their
players each play a game of their own. Scenes `activity_section_grouped` (and Light),
`activity_section_nine`, `activity_section_nine_expanded` (in `ACTIVITY_SECTION_SCREENS`);
`activity_section_four_collapsed` and `activity_section_four_expanded` redrawn with mallory
on "Example Glider" (she played grace's "Example Quest", which would now share grace's card).
Devserver: `activity_groups` (a game of nine, one of three, two of one).

## 8. Devserver

- A scenario flag `[activity] game_icons = true` advertises the flag in discovery and READY.
- It accepts `steam_app_id`. For ids in a fixture table, for example 1000001 and 1000002
  (made-up ids), it publishes `icon` with fixture hashes.
- It serves `game-icons/steam/<hash>.webp` from `fixtures/game-icons/`, which holds made-up
  32×32 WebP files.
- It answers `GET /game-icons/steam/{id}` (amended 2026-11-28: `POST /game-icons/steam/lookup`
  with `{"app_id": <id>}`, §6.7).
- Fault fixtures:
  - an id whose icon is 404 at first and present after 2 s (the race);
  - an oversized WebP (refused);
  - a non-square one (refused);
  - a 200 that is not WebP.
- It never imitates Steam: the server's Steam fetch is server-side and is tested there.

## 9. Testing

**Server**
- Gateway eunit:
  - `parse_input` keeps a valid `steam_app_id`;
  - it drops only the key when the id is 0, negative, too large or a string;
  - it always drops a client `icon`;
  - `parse_validated` keeps a well-formed `icon` and drops `steam_app_id`;
  - an unchanged input costs no RPC;
  - `visible/3` still hides everything.
- API, with `fetchExternal` and `getMetadata` mocked; no live Steam in CI:
  - Steam answers: success; `success: 15`; invisible; no `community_icon`; a non-hex hash; a 5xx;
    a timeout; JSON over the cap.
  - Images: non-square, oversized, animated, NSFW-blocked.
  - The host allow-list: no other host is ever requested, checked by asserting on the mock.
  - Single flight: two validations cause one fetch.
  - The 1.5 s budget: a slow fetch gives no `icon` and then a stored row.
  - Lifetimes and refresh on a hash change; the per-user and instance rate limits.
  - `feature_game_icons` 0 strips the id and makes zero Steam requests; discovery and READY flags.
  - The admin block; the own lookup route and its 404 when off.
- Media proxy: `game-icons/steam/<hash>.webp` resolves; `size` is clamped to 16..64; an unknown
  owner or a bad hash gives 404.

**Client**
- Proto: lenient `icon` reading over garbage; `steam_app_id` written only under §5.1; `Debug`
  prints neither.
- Core: frame matrix (flags × `GameKey` × hidden/invisible/streaming). Zero game-icon requests
  while `game_icons` is false, checked by counting effects. The own lookup's once-plus-retry rule.
- Platform: restricted-load caps (body, header edge, non-square, non-WebP, off-host URL refused
  before any request, redirect off the host); `DecodeKind::of_url`.
- UI: the goldens of §7.5. The row height is unchanged with the icon (`game_row_height`).

**Cross-seam (amended 2026-11-28, whole-branch reviews)**
- `packages/constants/fixtures/game_icons/` in the fork holds a `validate_activities` request and
  answer that both the gateway eunit (`game_icons_rpc_fixture_tests.erl`: the request it builds,
  how it reads the answer) and the API vitest (`PresenceActivitiesGameIcons.test.ts`: the answer
  it gives) test against, and the storage key string that both an API vitest
  (`GameIconStorageKey.test.ts`) and the media proxy's `asset_path.rs` tests pin. Its README names
  every reader.

## 10. Rollout

Either order is safe, because the client is flag-gated, an old gateway drops `steam_app_id`
(§3.2), and old clients ignore `icon`. (Amended 2026-11-28: between the server images, roll
media-proxy first, since an old proxy ignores `follow_redirects`; see the fork's
`DEPLOY-game-icons.md`, which also says what a rollback really leaves behind.) The recommended order lets Charles check it end to end at
once **[our call]**:

1. **Fork PR** (one): schema and gateway parsers, validator, table, fetcher, media proxy kind,
   limit key, capability, admin and own-lookup routes, OpenAPI, docs, and the tests of §9.
2. **Deploy:**
   - `pin-images.sh <tag>`, then apply, then `upgrade.sh`. This needs api, worker, gateway and
     media-proxy images.
   - The gateway restart briefly disconnects clients (*Activity §15.2*).
   - No DDL: production is the Postgres key-value backend, so `game_icons` rows are created on
     first write. The Cassandra target schema is updated for dev only.
   - Check that `feature_game_icons` is listed on the limits page.
3. **Client PRs** against the devserver: proto and flag, then core, then platform restricted
   kind, then UI and goldens.
4. **Nightly.** Charles's checklist:
   - his Steam game shows its icon to a second account in the member list and the popout within
     a few seconds;
   - an added game shows the glyph;
   - "Don't show" removes both;
   - setting the limit to 0 makes rows go back to the glyph after a reconnect, and no Steam
     request is logged.

## 11. Decided (Charles, 2026-11-28)

Charles approved the design on 2026-11-28 and answered the three open questions:

1. **D1: May the Steam app id be sent to the server?** Charles: "yes". The app id is sent, for
   Steam games, on servers that advertise `game_icons`, only while the game is shared (§5.1,
   §5.4). This amends *Activity §9.4*, which carries a dated note pointing here.
2. **D2: Profile card icon size.** Charles: "take whatever fits well". He had not seen the card
   (it is the "Playing" card of the profile popout and modal, `activity_card_view`), so the size
   is the builder's call. **[orchestrator]** 32 px at 100 %, the size of Steam's source, which
   fits the card's two-line column exactly and is never upscaled (§7.3).
3. **D3: Icons also in DM, friends and voice rows?** Charles: "not sure about this, lets get back
   to that later". Out of scope for v1. Those places keep the controller glyph (§7.4), and the
   question is a follow-up to raise with Charles after v1 ships (§12).

## 12. Deferred

| Item | What it would need |
|---|---|
| Republish running presences when a slow first fetch finishes | an API-to-gateway call to re-validate the sessions playing that app id |
| Icons for Epic, GOG, Lutris and Heroic games | an id per launcher on the wire and a source per launcher on the server, each with its own legal and endpoint check |
| Larger icons (64 px or more) | a source that has them: Steam's `clienticon` `.ico` through appinfo (a Steam client session) or the local cache (Approach B) |
| A `fluxer_admin` page for the icon table | the routes of §6.6 exist already |
| Icons in the web client | read `icon` and build the same media URL |
| Icons in the DM list, friends list, voice rows, call tiles and the own user-area line (D3) | **raise with Charles after v1 ships**; then the tile of §7.3 at the row's size in each place, with its goldens |
| `game_icons_upstream`: serve stored icons, fetch nothing new (§6.5) | an instance config read by the validator before a fetch; folded into the limit in v1 |
