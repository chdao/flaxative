# Fluxer Native Member Cosmetics Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Members dress up their row in a community's member list: a **banner** behind the row (anchored right, fading toward the name, still by default, animated only while the row is hovered) and a **font** for their own name. Both are chosen per community, with "set everywhere". Banners are stored on Charles's Fluxer server fork, uploaded by the instance admin or by communities, and wearable in any community. Fonts are instance-only. Flaxative draws them (Sub-project 21, "Member cosmetics"; numbered 15 when planned, renumbered by #1486; supersedes #1414, builds on #1413).

**Architecture:** Two halves, each testable alone.
- **Server (fork `charles/fluxer`):** new logical tables (`guild_nameplates`, `guild_nameplates_by_id`, `nameplate_wearers`, `font_wearers`, `cosmetic_fonts`) and new columns on `guild_members` and `guilds`; a banner pipeline (`decodeValidatedImage` with `AssetKind 'nameplate'`, then `sharp` to 640×128 WebP); a TypeScript sfnt validator for fonts; guild, member, user and admin routes; one optional `cosmetics` key on the member object, set in `mapMemberFields`, which reaches READY, the member list, ADD and UPDATE without gateway code; one new event `GUILD_NAMEPLATES_UPDATE`; worker jobs that clear wearers; the media proxy serving `nameplates/…` and raw `cosmetic-fonts/…`; the capability in `/.well-known/fluxer` and READY; a "Cosmetics" page in `fluxer_admin`, whose image the fork starts building.
- **Client (Flaxative):** `fluxer-proto` types; `fluxer-api` calls; devserver routes, fields, scenarios and pictures; per-account `Session::member_cosmetics: bool` (no probe); a per-account cosmetics store in `fluxer-core` (catalogue, community banner lists, actions, selectors); in `fluxer-ui` viewport-limited member-list image requests, row-level hover, the banner layer (fade and scrim), hover animation, a font registry fed by a validated, allow-listed font fetch, the picker and "Edit community profile", the community Banners tab, moderation actions and the "Show member name styles" toggle.

**Tech Stack:** Server: TypeScript (API, vitest with the in-memory harness), Erlang (gateway, eunit), Rust (media proxy, `fluxer_admin`). Client: as before (Rust 1.98.1, iced 0.14, tokio, axum devserver). **New direct dependencies, client only, both already in `Cargo.lock` at these versions:** `ttf-parser 0.25` and `cosmic-text 0.15` in `fluxer-platform` (Task 28). **No new server dependency.** A task that finds it needs another one stops and asks.

**Spec:** `docs/superpowers/specs/2026-11-25-fluxer-native-member-cosmetics-design.md` (cited as *spec §n*; its open questions as *Q1–Q12*, all at their defaults as approved by Charles on 2026-11-25). The agent contract is `CLAUDE.md`.

## Global Constraints

- Everything in the earlier plans' Global Constraints still applies (client):
  - The crate rules of `CLAUDE.md`: `fluxer-core` has no I/O, no clock and no randomness; `fluxer-ui` has no I/O path but the sanctioned ones. This plan widens the sanctioned image path by one method (Decision 5) and adds no other.
  - **Server data never panics or hangs the client** (spec §2 anti-goals): every new field is lenient (a bad value becomes "none"), and every font goes through Task 28's validator before `iced::font::load`.
  - No tokens in the repo, fixtures, logs, `Debug` output or test output.
  - Nothing on Charles's desktop: every `cargo` command outside `cargo xtask ci` runs under `dbus-run-session` with `FLUXER_GAMES_FORBID=1 FLUXER_OVERLAY_FORBID=1 FLUXER_CAMERA_FORBID=1 FLUXER_KWIN_FORBID=1 FLUXER_NO_DESKTOP_NOTIFICATIONS=1`.
  - **Never contact `fluxer.forked.io` from any test, server or client.** Client tests run against `fluxer-devserver`; server tests run in the API's in-memory harness (`createApiTestHarness`), gateway eunit and media-proxy unit tests.
- **Capability rule [Charles, 2026-11-25]:** "make sure the server emits that capability to the client so that we don't poke servers that don't have it."
  - The server advertises `features.member_cosmetics: true` in `/.well-known/fluxer` **and** `"member_cosmetics"` in READY's `gateway_features`, as `presence_activities` does.
  - The client keeps `Session::member_cosmetics: bool`: set from discovery, replaced by every READY (a READY without the list says no), `false` after logout and before discovery.
  - **There is no probe.** While the flag is `false`, the client sends **zero** cosmetics requests for that session: no catalogue, no community banner list, no choice, no blocklist, no upload, no admin route, no font or banner download is *needed* (member payloads cannot carry cosmetics there). An absent key means unsupported.
  - Pinned: `no_cosmetics_request_without_capability` (Task 19) and `upstream_server_gets_zero_cosmetics_requests` (Task 34).
- **Names, exactly as spec §5:**
  - Routes: `GET /cosmetics/catalogue`; `GET|POST /guilds/{g}/nameplates`; `PATCH|DELETE /guilds/{g}/nameplates/{id}`; `PUT /guilds/{g}/members/@me/cosmetics`; `PUT /users/@me/cosmetics/everywhere`; `DELETE /guilds/{g}/members/{u}/cosmetics`; `GET|PUT /guilds/{g}/nameplate-blocklist`; `GET|POST /admin/cosmetics/nameplates`; `PATCH|DELETE /admin/cosmetics/nameplates/{id}`; `GET|POST /admin/cosmetics/fonts`; `PATCH|DELETE /admin/cosmetics/fonts/{id}`; `GET /admin/guilds/{g}/nameplates`; `DELETE /admin/guilds/{g}/nameplates/{id}`.
  - Member key `cosmetics: {nameplate: {id, asset} | null, name_font: {id, asset, format, family} | null}`, omitted when both are null, **never with a source guild id**.
  - Shapes `Nameplate {id, guild_id: id|null, name, asset, animated, user?, worn_by?}` and `Font {id, display_name, family, asset, format, licence, licence_url, attribution}`.
  - Event `GUILD_NAMEPLATES_UPDATE {guild_id, nameplates: Nameplate[]}`; no event for the instance catalogue.
  - Errors `UNKNOWN_NAMEPLATE` (404), `UNKNOWN_COSMETIC_FONT` (404), `MAX_GUILD_NAMEPLATES` (400), `NAMEPLATE_BLOCKED_IN_GUILD` (403), `MAX_INSTANCE_FONTS` (400); font rule failures are `INVALID_FORM_BODY` with one reason code per rule.
  - ACLs `cosmetics:list`, `cosmetics:create`, `cosmetics:update`, `cosmetics:delete`; guild banner admin under `asset:purge`.
  - Audit actions `NAMEPLATE_CREATE = 133`, `NAMEPLATE_UPDATE = 134`, `NAMEPLATE_DELETE = 135` (the next free numbers after 132 on fork `a654f1286`); moderator reset is `MEMBER_UPDATE` with `changes` on `nameplate_id`/`name_font_id`; blocklist edits are `GUILD_UPDATE`; admin writes go through `recordAdminWrite`.
  - Capability `features.member_cosmetics`, gateway feature `member_cosmetics`.
- **Limits and constants (spec §5.1, Q4):** `max_guild_nameplates` (guild, default 20); `nameplate_upload_max_size` (guild, default 4 MiB); `feature_member_cosmetics` (user, 1 stock and 1 restricted); `MAX_INSTANCE_NAMEPLATES = 200`; `MAX_INSTANCE_FONTS = 24`; `FONT_MAX_BYTES = 1 MiB`; `NAMEPLATE_STORED_MAX_BYTES = 1.5 MiB`; `MAX_NAMEPLATE_BLOCKLIST = 200`; `NAMEPLATE_NAME` 2–32 characters.
- **Banner format (spec §5.2):** upload is a data URI of PNG, JPEG, WebP, GIF or APNG (AVIF, HEIC, JXL, SVG refused), at most `nameplate_upload_max_size`, source at least 320×64; NSFW refused at upload (`EXPLICIT_IMAGERY_BLOCKED_KINDS`); banned hashes refused. Normalised to **exactly 640×128**, `fit: cover`, centre crop; WebP (animated if the source animates, else static at quality 85); metadata stripped; animations ≤ 8 s and ≤ 150 frames or refused (never truncated); stored result ≤ 1.5 MiB or refused. Hash `md5[0..8]`, `a_` prefix when animated. Storage `nameplates/{nameplate_id}/{digest}`. Still URL `{media}/nameplates/{id}/{hash without a_}.webp`; animated `{media}/nameplates/{id}/{a_hash}.webp?animated=true`. The path has no guild id.
- **Font rules (spec §5.3), server and client alike:** static TrueType (`0x00010000` with `glyf`+`loca`) or CFF OpenType (`OTTO` with `CFF `), ≤ 1 MiB; WOFF, WOFF2 and `ttcf` refused; 6 ≤ table count ≤ 48, every table inside the file and none overlapping; required `cmap head hhea hmtx maxp name post OS/2`; absent `fvar gvar avar HVAR VVAR MVAR CFF2 STAT COLR CPAL SVG  sbix CBDT CBLC EBDT EBLC Silf Glat Gloc Feat`; `numGlyphs` ≤ 20,000; a family name (name id 16, else 1), printable, ≤ 64 characters, not "Fluxer Sans" or "Fluxer Mono", not another instance font's family; `OS/2.fsType` bit `0x0002` clear; `licence`, `licence_url` and `attribution` required. Stored verbatim at `cosmetic-fonts/{font_id}/{hash}.{ttf|otf}`, served as `font/ttf`/`font/otf`, `nosniff`, immutable. Client only: validation inside `catch_unwind` on a blocking worker with a 2 s budget; at most **12 fonts and 8 MiB per app run**; deduplicated by content hash across instances; refused if the family equals a bundled family or a family already loaded with another hash; unusable if the advance of "W" at 16 px is < 6 px or the x-height is < 30 % of the em. **A server font is applied to the member-list name only** (Q6).
- **Drawing rules (spec §5.9, Q11):** the banner fills the row rectangle, cover-scaled from 5:1, anchored right, cropped vertically from the centre; alpha fade from transparent at x = 30 % of the row width to opaque at 70 %; a scrim in the row-background colour behind the name and status/game lines, the text width plus 8 px, at 55 % alpha in Dark and 70 % in Light; `text_chat` keeps WCAG contrast ≥ 4.5:1 over pure white and pure black banners in both themes; name colour, crown, presence dot and controller icon unchanged and drawn above; offline rows at `OFFLINE_OPACITY` 0.3 including the banner; shown in streamer mode; the name in the member's font at 16 px on a 20 px line, single-line ellipsised, falling back to `FONT_SANS_MEDIUM`.
- **Animation rules [Charles]:** banners animate **only while their row is hovered**, from the first frame; `gif_auto_play` never makes them autoplay; no animation under `reduced_motion` or when `playback_allowed` is false; one animation at a time.
- **Performance budget (spec §7):** images are requested only for rows within the viewport ± one screen; ≤ 40 distinct still banners decoded (≤ 13 MB at 2x) inside the 96 MiB UI budget; animations decoded at 1x height when the scale factor is 1.
- **Privacy and security (spec §2, §6.4):**
  - **Nothing from third-party hosts.** Banner and font URLs are built only from the account's own `endpoints.media`; the image cache refuses a cosmetics URL whose origin fails `MediaHttp::allows`.
  - No payload, event, error or URL names a banner's source community to anyone but the wearer (picker) and admins. A non-member asking to wear a community banner gets `UNKNOWN_NAMEPLATE`. `worn_by` is shown only to the source community's members and to admins.
  - Font and image bytes are size-capped while streaming, never after.
- **Goldens:** drawn only in the `fluxer-native-shots:u2204` docker image on lavapipe (`docs/screenshots/README.md`, "The screenshot tests"; the rule PR #1394 followed): `WGPU_BACKEND=vulkan VK_ICD_FILENAMES=/usr/share/vulkan/icd.d/lvp_icd.x86_64.json`, `--user "$(id -u):$(id -g)" -e HOME=/tmp`. Never from a hardware GPU. New scenes are drawn in Dark and in Light (`light_<name>`), added to a new `COSMETICS_SCREENS` const in `crates/fluxer-ui/tests/screenshot_suite.rs`, and listed in `docs/screenshots/README.md`. **No existing golden changes, except `settings_accessibility.png` in Task 33.** Every other PR shows `git diff --name-only origin/cosmetics -- fixtures/golden` listing added files only. `UPDATE_GOLDEN=1` is only ever run for the PR's own new scenes (and, in Task 33, that one changed scene).
- **Resource rules for agents (2026-11-24 incident):** at most **4 compiling agents across all workflows**, each with `CARGO_BUILD_JOBS=6`, `CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_INCREMENTAL=0`; check `free -g` (≥ 20 GB available) and `df -h /home` (≥ 300 GB free) before starting a wave; one target dir per worktree under `~/src/fluxer-native-target/` (client) or the worktree's own `target/` (server Rust), deleted when the task is merged; no binaries, images or large logs in `/tmp` or the scratchpad (tmpfs). Server images are built **only by the fork's CI**, never locally.
- **Server repository and branching:**
  - Repo `~/src/fluxer-activities` (remote `origin` = `ssh://git@git.forked.io/charles/fluxer.git`). Its local `main` is stale; base everything on **`origin/main` = `a654f1286`** (the deployed `2026.1120.185209-sb.a654f1286`).
  - Integration branch `feature/member-cosmetics`, cut from `a654f1286` by the orchestrator before Task 1. Task branches `cosmetics-<N>-<slug>` from `origin/feature/member-cosmetics`; worktrees `~/src/fluxer-cosmetics-wt/s<N>`; PRs on `charles/fluxer` target `feature/member-cosmetics`.
  - **Merging into the fork (task PRs and the final PR to `main`) is Charles's**, unless he delegates it: the fluxer-native merge authority does not cover the fork.
  - Server issues live in **this** repo's tracker (`charles/fluxer-native`), each saying so in its first line. Server PR titles: `Member cosmetics N: <name> (charles/fluxer-native#<issue>)`.
- **Server tests, run locally:** `pnpm install --frozen-lockfile` once per worktree, then `pnpm --filter fluxer_api exec vitest run <files>` (in-memory Cassandra executor and mock KV: no services), `pnpm typecheck`, `pnpm lint`; packages under `packages/*` with `pnpm --filter @fluxer/<pkg> test` where they have tests. Gateway: `rebar3 eunit --module=<m>` and `rebar3 compile` inside `erlang:28.5.0.8-slim` (the gateway Dockerfile's base), worktree mounted, `--user` set. Media proxy and admin: `cargo test -p fluxer-media-proxy` / `cargo test -p fluxer_admin` with `CARGO_BUILD_JOBS=6`; if the media proxy's native libraries are missing, `make native-deps` into the worktree's `dist/` (never system-wide) or run inside the Dockerfile's builder stage. Each PR lists what it ran and what it could not.
- **Production database is the Postgres key-value backend** (`FLUXER_DATABASE_BACKEND=postgres` in `~/projects/fluxer/k8s/10-config.yaml`; fork `.forgejo/SYNC-NOTES.md` "Database"), not Cassandra. Logical tables are rows of one table, created on first write; no DDL runs. Every new query must be one `PostgresKvQueryExecutor` can plan (equality on the partition key and a clustering prefix; no secondary-index or `ALLOW FILTERING` reads). Pinned by `cosmetics_queries_are_planned_by_postgres_kv` (Task 5).
- **Client repository and branching:**
  - Client work starts only when **both** the multi-instance branch has merged into `settings` **and** #1413 (game-activity block in member rows) has landed on `settings`. The orchestrator then cuts the integration branch **`cosmetics`** from `origin/settings`.
  - What depends on multi-instance: the capability and the cosmetics store live in each account's `App` (`app.session`, `app.cosmetics`) under `Client`/`Machine`; the media-host allow-list is the union of all accounts' origins (`AllowedOrigins`, `MachineRuntime::set_media_hosts`); the font registry is machine-wide and deduplicated across accounts; the "Show member name styles" toggle is a machine-local setting (`MachineSettings`); the picker lists the front account's communities. What depends on #1413: the three-line row the banner must fill, and its goldens.
  - Task branches `cosmetics-<N>-<slug>` from `origin/cosmetics`; worktrees `~/src/fluxer-native-wt/cos-<N>`; target dirs `~/src/fluxer-native-target/cos-<N>`; PRs target `cosmetics`. Merging `cosmetics` into `settings` is Charles's.
  - Never `git stash`. Never merge your own branch.
- **Issues:** label `task`, milestone `Member cosmetics`, title `Member cosmetics N: <name>`. Commits carry `Refs #<issue>` (server commits: `Refs charles/fluxer-native#<issue>`). Client PR titles `Member cosmetics N: <name> (#<issue>)` with `Closes #<issue>`. Commit trailer `Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>`.
- **The gate:** client `FLUXER_SCREENSHOT_TESTS=1 cargo xtask ci`, green locally and on both runners; server, the commands above for every touched component, all green.
- **Registries are append-only:** `UserAction`, `ApiRequest`, `ApiResult`, `CoreEvent`, `Effect`, `DispatchEvent`, `GuildTab`, `SettingsTab`, `AuditLogActionType`, `LimitKey`, `AdminACLs`, `APIErrorCodes`. Registration files take short additions only and conflicts in them keep both sides: `lib.rs`/`mod.rs`, READMEs, `Cargo.toml`s, `crates/fluxer-core/src/{app.rs,event.rs,effect.rs}`, `crates/fluxer-ui/src/app.rs` routing arms, `crates/fluxer-ui/tests/{screenshots.rs,screenshot_suite.rs}`, `crates/fluxer-devserver/src/http.rs` routes, `docs/parity/*`; server `Tables.ts`, `tools/dev/cassandra_target_schema.json`, `packages/constants/src/*`, `fluxer_api/src/api/openapi/openapi.json` (regenerated, never hand-merged), `event_atoms.erl`.
- **Strings:** the new user-visible strings are the spec's, word for word: "Edit community profile", "Name banner", "Name font", "Name style", "Use in all my communities", "Use in all communities", "None", "Instance", "Default", "Save", "Remove", "Banners", "Banners from other communities", "Block this banner here", "Reset banner and font", "Show member name styles". Error texts written by a task are listed in its PR and collected by Task 35.

## Decisions made in the plan

The spec leaves these to the plan. Each is final for the tasks below.

1. **One server integration branch, one PR into `main`.** Spec §9 lists two fork PRs (API, then admin). The admin page needs the API routes, and Charles merges the fork, so the whole server half lands as `feature/member-cosmetics` → `main` in Task 15, with the admin page and the CI change as their own commits.
2. **"Images built and tagged" before `main`.** Task 14 makes `build-images.yaml` push the moving `soundboard` tag only for `refs/heads/main`. Task 15 then dispatches the workflow on `feature/member-cosmetics`, which yields immutable `2026.1120.185209-sb.<sha9>` tags for api, gateway, media-proxy, app-proxy-self-hosted and admin, without touching what `:soundboard` points at. Deploying is Charles's.
3. **Production is Postgres KV**, so spec §9 deploy step 4 (Cassandra CREATE/ALTER at startup) does not apply in production: no DDL runs, rows are created on first write. The Cassandra target schema is still updated for dev (Global Constraints).
4. **Capability is a `bool`, not `CosmeticsSupport`.** Charles's rule removed the probe, so the soundboard-style three-state enum has nothing to be "unknown" about: the flag mirrors `presence_activities`.
5. **Font bytes travel the sanctioned image path.** `fluxer_ui::images::ImageLoader` gains `fn load_restricted(&self, url: Url, kind: RestrictedKind) -> BoxFuture<'static, Result<RestrictedBytes, ImageError>>` with `RestrictedKind::{NameplateStill, NameplateAnimated, Font}` and a default body returning `ImageError("unsupported")`. `fluxer-platform::images::ImageCache` implements it with the media-host check, a streaming byte cap (`FONT_MAX_BYTES` for fonts, 1.5 MiB for banners), the existing disk cache, and (fonts) Task 28's validation. `Images::request_restricted` calls it through `Task::perform`. No new port, no new injection. `CLAUDE.md`'s sentence on remote images gains "and cosmetics fonts through `ImageLoader::load_restricted`" (Task 25).
6. **The allow-list is enforced on `load_restricted` only.** Ordinary `load` is unchanged, because avatars, embeds and Twemoji have paths this plan does not audit. A follow-up issue (Task 35) proposes enforcing it everywhere.
7. **"Set everywhere" answers `202 {guild_count, skipped_count}`.** Spec §5.4 says `202 {guild_count}` and §5.6 says the response gives the skipped count. The route runs the cheap checks synchronously (membership of every target guild, each target's blocklist, the source membership for a community banner), answers both counts, and enqueues the writes and dispatches.
8. **Cosmetics UI appears only with the capability.** "Edit community profile" (its sheet has only cosmetics sections), the Profile "Name style" card, the Banners tab, the Moderation list and the two member-menu rows are hidden when `member_cosmetics` is false. So existing scenes, which run without the flag, keep their goldens.
9. **"Show member name styles" is always shown** (Accessibility → Visual), a machine-local setting `[accessibility] show_member_name_styles = true`. This is the one existing golden that changes: `settings_accessibility.png` (Task 33).
10. **Community sections of the picker:** when the picker opens, the client fetches `GET /guilds/{g}/nameplates` once per community of the account (rail order, at most 4 in flight), keeps the lists for the session, and keeps them fresh from `GUILD_NAMEPLATES_UPDATE` (the user is a member of each). Communities with no banners get no section.
11. **The unknown-font refetch** ("at most once a minute", spec §5.5) uses `Machine.clock`, the injected clock, so `fluxer-core` stays clock-free.
12. **Test fonts:** `fixtures/fonts/cosmetics-sans.ttf` (TrueType) and `fixtures/fonts/cosmetics-serif.otf` (CFF). Each is an OFL-1.1 font subset to Basic Latin (no `é`, no digits beyond 0–9, so a name with `é` shows the fallback), checked in with its `OFL.txt` and a `fixtures/fonts/README.md` naming the source and the subsetting command. Subsetting is done once by Task 18's author; the repo never runs it. The malformed corpus is **generated in the tests** from these two files (Tasks 7 and 28), not checked in.
13. **Banner pictures in the devserver** are drawn by the picture generator (`fluxer_devserver::images::nameplate_frames(id, animated)`), like every other devserver asset, plus one checked-in `fixtures/media/nameplate_sample.webp` (640×128, 3 frames) for the platform decode test.
14. **Out of this plan, as follow-up issues (Task 35):** the Flaxative "Instance" section (Q1 default: the `fluxer_admin` page comes first), the "Allow banners from other communities" switch (Q7's cheap extra), OTS sanitising (spec §6.1), "default for new communities" (Q5), allow-list everywhere (Decision 6).
15. **A user whose `feature_member_cosmetics` is 0 gets `MISSING_PERMISSIONS` (403)** on a wear; the spec names the check (§5.4 step 4) but no error.
16. **Optional server task 3** advertises `features.soundboard: true` [Charles, 2026-11-25]. The client's soundboard probe fallback is not changed (older fork builds and upstream still need it).

---

## Review Focus

The five failure modes most likely to bite real users that no single task's tests exercise, each pinned by a named test in the task that owns the code.

1. **An unrelated member write wipes, or brings back, a member's cosmetics.** A nickname change, a role change, a timeout or a rejoin writes the `guild_members` row through code that does not know the new columns. A cleared choice must also stay cleared after the member leaves and rejoins. Pinned:
   - `nick_and_role_changes_keep_cosmetics` (Task 5)
   - `rejoin_starts_without_cosmetics` (Task 10)
2. **The source community leaks.** A private community's id or name reaches a non-member through the member key, `GUILD_NAMEPLATES_UPDATE`, the catalogue, an error, the media path or `worn_by`. Pinned:
   - `no_payload_names_the_source_guild` (Task 9)
   - `non_member_wear_is_unknown_nameplate_not_forbidden` (Task 9)
   - `nameplates_event_goes_only_to_the_owning_guild` (Task 8)
3. **A hostile or broken font crashes, hangs or disguises the client.** Pinned:
   - `malformed_font_corpus_never_panics_or_overruns` (Task 28)
   - `font_validator_refuses_the_corpus` (Task 7)
   - `server_font_never_reaches_messages_or_popouts` (Task 29)
4. **A wearer keeps a banner they may no longer wear** because two things raced: leaving the source community while "set everywhere" is queued, a banner deleted while someone re-wears it, a block applied while the clearing job runs. Pinned:
   - `everywhere_job_rechecks_each_guild_before_writing` (Task 11)
   - `wear_after_delete_is_unknown_nameplate` (Task 10)
   - `block_during_clearing_leaves_no_wearer` (Task 11)
5. **A long member list eats memory or animates when it should not.** 1,000 rows and 200 distinct banners; scrolling; hover leaving a row; the window losing focus mid-animation. Pinned:
   - `scrolling_1000_members_keeps_banners_within_budget` (Task 34)
   - `hover_leave_returns_to_the_still_frame` (Task 27)
   - `unfocused_window_stops_the_banner_animation` (Task 27)

## Dependency graph and waves

```text
Task ← depends on        Task ← depends on          Task ← depends on
1  ← —                   13 ← 12                    25 ← —
2  ← —                   14 ← —                     26 ← 18, 22, 24, 25
3  ← — (optional)        15 ← 2, 4, 11, 12, 13, 14  27 ← 26
4  ← —                   16 ← 15                    28 ← 25
5  ← 1                   17 ← 16                    29 ← 22, 28
6  ← 1                   18 ← 16                    30 ← 21, 22, 26, 29
7  ← 1                   19 ← 16, 18                31 ← 21, 22, 26
8  ← 5, 6                20 ← 17, 19                32 ← 21, 22
9  ← 5, 8                21 ← 20                    33 ← 23, 26, 29
10 ← 9                   22 ← 20                    34 ← 27, 30, 31, 32, 33
11 ← 10                  23 ← —                     35 ← 15, 34
12 ← 7, 8, 10            24 ← —
```

No cycle. 35 tasks; Task 3 is optional and nothing depends on it. Server tasks 1–15 can start **today**. Client tasks 16–35 wait for the `cosmetics` branch (multi-instance merged into `settings`, #1413 landed); 16 also waits for Task 15 (the final OpenAPI document).

| Wave | Tasks | Phase | What lands |
|---|---|---|---|
| s1 | 1, 2, 3, 4, 14 | S | constants; the capability (first, per Charles); optional soundboard flag; media proxy; CI |
| s2 | 5, 6, 7 | S | tables; banner pipeline; font validator |
| s3 | 8 | S | community banner routes and event |
| s4 | 9 | S | the member key, wearing, moderator reset |
| s5 | 10 | S | the clearing jobs |
| s6 | 11, 12 | S | blocklist and everywhere; admin API and catalogue |
| s7 | 13 | S | `fluxer_admin` page |
| s8 | 15 | S | OpenAPI, docs, images built, deploy step for Charles |
| c1 | 16, 23, 24, 25 | D, C, U | proto; the setting; viewport and row hover; restricted loader |
| c2 | 17, 18, 28 | D, U | API calls; devserver; font validation |
| c3 | 19 | C | capability flag |
| c4 | 20 | C | cosmetics store |
| c5 | 21, 22 | C | actions; selectors |
| c6 | 26, 29, 32 | U | banner layer; name font; moderation |
| c7 | 27, 30, 31, 33 | U | hover animation; picker; Banners tab; toggle |
| c8 | 34 | A | acceptance |
| c9 | 35 | A | docs, parity, checklist, full review |

Server and client waves are independent and may overlap, inside the global cap of 4 compiling agents.

## File structure

New on the server (`fluxer_api/src/api/`):
- `cosmetics/{CosmeticsController,CosmeticsService,NameplateRepository,CosmeticFontRepository,CosmeticsMappers,WearCheck,NameplateImageService,FontValidator,CosmeticsCleanup}.ts`, `cosmetics/tests/*.test.ts`, `cosmetics/tests/fonts/` (fixtures)
- `admin/controllers/CosmeticsAdminController.ts`, `admin/services/AdminCosmeticsService.ts`
- `worker/tasks/{ClearNameplateWearers,ApplyCosmeticsEverywhere}.ts`
- `database/types/CosmeticsTypes.ts`; `packages/schema/src/domains/cosmetics/CosmeticsSchemas.ts`; `packages/constants/src/CosmeticsConstants.ts`
- `fluxer_admin/src/routes/cosmetics.rs`, `fluxer_admin/src/templates/pages/cosmetics.rs`, `fluxer_admin/src/templates/pages/guild_detail_tabs/banners.rs`
- `.forgejo/DEPLOY-member-cosmetics.md`, `.forgejo/k8s-changes-member-cosmetics.patch`

New in the client:
- `crates/fluxer-proto/src/models/cosmetics.rs`; `crates/fluxer-api/src/cosmetics.rs`
- `crates/fluxer-devserver/src/cosmetics.rs`; `fixtures/cosmetics/*`; `fixtures/fonts/*`; `fixtures/scenarios/{cosmetics,cosmetics_unsupported,cosmetics_large}.toml`
- `crates/fluxer-core/src/cosmetics/{mod.rs,catalogue.rs,guild_lists.rs,actions.rs}`; `crates/fluxer-core/src/selectors/cosmetics.rs`
- `crates/fluxer-platform/src/cosmetic_fonts.rs`
- `crates/fluxer-ui/src/cosmetic_fonts.rs` (registry); `crates/fluxer-ui/src/widgets/nameplate.rs`; `crates/fluxer-ui/src/screens/main/cosmetics_picker.rs`; `crates/fluxer-ui/src/screens/main/modals/community_profile.rs`; `crates/fluxer-ui/src/screens/entity_settings/guild/banners.rs`

---

## Phase S — the server fork (`charles/fluxer`, from `a654f1286`)

Every task in this phase: repo `~/src/fluxer-activities` remote `charles/fluxer`, branch from `origin/feature/member-cosmetics` (cut from `origin/main` `a654f1286`), PR into `feature/member-cosmetics`. Any task adding a route regenerates `fluxer_api/src/api/openapi/openapi.json` (`pnpm openapi:generate`) and `pnpm openapi:validate` passes.

### Task 1: Constants, limits, errors, ACLs, audit actions, rate limits

**Phase:** S · **Depends on:** — · **Repo:** server

**Files:**
- Create: `packages/constants/src/CosmeticsConstants.ts` (`MAX_INSTANCE_NAMEPLATES = 200`, `MAX_INSTANCE_FONTS = 24`, `FONT_MAX_BYTES = 1_048_576`, `NAMEPLATE_STORED_MAX_BYTES = 1_572_864`, `MAX_NAMEPLATE_BLOCKLIST = 200`, `NAMEPLATE_NAME_MIN = 2`, `NAMEPLATE_NAME_MAX = 32`, `NAMEPLATE_WIDTH = 640`, `NAMEPLATE_HEIGHT = 128`, `NAMEPLATE_MIN_SOURCE = {width: 320, height: 64}`, `NAMEPLATE_MAX_FRAMES = 150`, `NAMEPLATE_MAX_DURATION_MS = 8000`, `INSTANCE_SCOPE = 0n`)
- Modify:
  - `packages/constants/src/LimitConfigMetadata.ts`, `packages/limits/src/LimitDefaults.ts`: `max_guild_nameplates` (guild, 20), `nameplate_upload_max_size` (guild, 4 MiB), `feature_member_cosmetics` (user, 1 in stock and restricted)
  - `packages/constants/src/ApiErrorCodes.ts` and `packages/errors`: the five errors of Global Constraints; `packages/constants/src/ValidationErrorCodes.ts`: font reason codes `FONT_BAD_MAGIC`, `FONT_TOO_LARGE`, `FONT_TABLE_COUNT`, `FONT_TABLE_BOUNDS`, `FONT_TABLE_OVERLAP`, `FONT_MISSING_TABLE`, `FONT_FORBIDDEN_TABLE`, `FONT_TOO_MANY_GLYPHS`, `FONT_BAD_FAMILY`, `FONT_RESERVED_FAMILY`, `FONT_DUPLICATE_FAMILY`, `FONT_EMBEDDING_RESTRICTED`, `FONT_LICENCE_REQUIRED`
  - `packages/constants/src/AdminACLs.ts`: `COSMETICS_LIST/CREATE/UPDATE/DELETE` = `cosmetics:list|create|update|delete`
  - `packages/constants/src/AuditLogActionType.ts`: `NAMEPLATE_CREATE = 133`, `NAMEPLATE_UPDATE = 134`, `NAMEPLATE_DELETE = 135`
  - `fluxer_api/src/api/rate_limit_configs/GuildRateLimitConfig.ts`: `NAMEPLATE_UPLOAD` (10 per 600 s per guild), `MEMBER_COSMETICS_UPDATE` (10 per 60 s), `MEMBER_COSMETICS_EVERYWHERE` (2 per 600 s)
  - `packages/constants/src/AssetFormatPolicy.ts`: `AssetKind` `'nameplate'` (PNG, JPEG, WebP, GIF, APNG; `animated: 'allowed'`; 320×64 min), added to `EXPLICIT_IMAGERY_BLOCKED_KINDS`
- Test: `packages/constants/src/tests/CosmeticsConstants.test.ts`, `fluxer_api/src/api/rate_limit_configs/tests/CosmeticsRateLimits.test.ts`

**Produces:** the names above, imported by every later server task.

- [ ] **Step 1: Failing tests.**
  - `limit_defaults_match_spec`: `max_guild_nameplates` 20, `nameplate_upload_max_size` 4,194,304, `feature_member_cosmetics` 1 for stock and restricted; each key has scope and metadata (so the admin limit page lists it).
  - `audit_numbers_are_133_to_135_and_unique`: no other member of `AuditLogActionType` uses 133–135.
  - `nameplate_kind_refuses_avif_heic_jxl_svg` and `nameplate_kind_is_explicit_imagery_blocked`.
  - `cosmetics_acls_exist`.
  - `rate_limit_configs_match_spec`: the three configs with the numbers above.
- [ ] **Step 2:** run → FAIL. **Step 3:** implement. **Step 4:** run → PASS; `pnpm typecheck`, `pnpm lint`.
- [ ] **Step 5: Commit** `feat(cosmetics): constants, limits, errors, ACLs, audit actions`.

### Task 2: The capability: discovery and READY, and the event's atom

**Phase:** S · **Depends on:** — · **Repo:** server (API, then gateway; one flag in two places cannot land apart)

**Goal:** spec §5.7 and Charles's rule: the first thing the server half ships is the advertisement the client relies on to never poke a server without it. Also the gateway's knowledge of `GUILD_NAMEPLATES_UPDATE`.

**Files:**
- Modify: `fluxer_api/src/api/instance/InstanceController.ts` (`member_cosmetics: true` next to `presence_activities`), `fluxer_gateway/src/session/session_ready_dispatch.erl` (`gateway_features()` returns `[<<"presence_activities">>, <<"member_cosmetics">>]`), `fluxer_gateway/src/utils/event_atoms.erl` (`guild_nameplates_update`), `fluxer_gateway/src/session/session_passive.erl` (passive handling as for `GUILD_SOUNDBOARD_SOUND_*`), `fluxer_docs` instance and gateway pages
- Test: `fluxer_api/src/api/instance/tests/MemberCosmeticsDiscovery.test.ts`, `fluxer_gateway/test/member_cosmetics_features_tests.erl`

- [ ] **Step 1: Failing tests.**
  - `well_known_advertises_member_cosmetics`: `GET /.well-known/fluxer` has `features.member_cosmetics === true` and still `presence_activities === true`.
  - `ready_gateway_features_lists_member_cosmetics` (eunit): `gateway_features()` contains both binaries, in that order.
  - `guild_nameplates_update_atom_round_trips` (eunit): the event name maps to the atom and back.
  - `passive_session_forwards_guild_nameplates_update` (eunit), modelled on the soundboard's passive test.
- [ ] **Step 2–4:** FAIL → implement → PASS (vitest file; `rebar3 compile` and `rebar3 eunit --module=member_cosmetics_features_tests` in the Erlang image).
- [ ] **Step 5: Commit** `feat(cosmetics): advertise member_cosmetics in discovery and READY`.

**Note:** the flag is on the integration branch before the routes exist. Nothing deploys the branch before Task 15, which checks every route is there.

### Task 3 (optional, independent): Advertise `features.soundboard`

**Phase:** S · **Depends on:** — · **Repo:** server · **Optional:** nothing depends on it; it may land on `main` on its own.

**Goal:** [Charles, 2026-11-25] with the new build, Flaxative stops probing for the soundboard: it already prefers `features.soundboard` over its probe (#1407). The client's probe fallback is not changed.

**Files:** Modify `fluxer_api/src/api/instance/InstanceController.ts` (`soundboard: true`), the instance docs page. Test: `fluxer_api/src/api/instance/tests/SoundboardDiscovery.test.ts`.

- [ ] **Step 1: Failing test.** `well_known_advertises_soundboard`: `features.soundboard === true`.
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5: Commit** `feat(soundboard): advertise the soundboard in discovery`.

### Task 4: Media proxy: `nameplates/` and raw `cosmetic-fonts/`

**Phase:** S · **Depends on:** — · **Repo:** server (`fluxer_media_proxy`, Rust)

**Files:**
- Modify: `fluxer_media_proxy/src/server/asset_path.rs`: `"nameplates"` in `parse_standard_asset_path` as `AssetKind::Nameplate` with a snowflake owner key; `parse_sound_path` generalised to `parse_raw_asset_path` over an allow-list `[("sounds", …existing…), ("cosmetic-fonts", ["ttf", "otf"])]`; content types `font/ttf`, `font/otf`; `X-Content-Type-Options: nosniff`; `Cache-Control: public, max-age=31536000, immutable`. `fluxer_media_proxy/src/server/format_policy.rs` (Nameplate's output formats as banners'). `routes/dispatch.rs` (routing).
- Test: unit tests in `asset_path.rs`; `routes/dispatch.rs` tests beside the existing ones (L898-934).

- [ ] **Step 1: Failing tests.**
  - `parses_nameplate_still_and_animated`: `nameplates/1420000000000000001/1f2e3d4c.webp` → `Nameplate`, still; `nameplates/1420000000000000001/a_1f2e3d4c.webp?animated=true` → animated.
  - `nameplate_owner_must_be_a_snowflake`: `nameplates/abc/…`, `nameplates/0x1/…`, a 30-digit owner → `None`.
  - `nameplate_path_with_extra_segment_is_refused`.
  - `serves_fonts_raw_with_type_and_nosniff`: `cosmetic-fonts/{id}/9a8b7c6d.ttf` → `font/ttf`, `nosniff`, immutable; `.otf` → `font/otf`.
  - `refuses_other_font_extensions`: `.woff`, `.woff2`, `.ttc`, `.svg`, `.TTF` → 404.
  - `sounds_paths_unchanged`: the existing sound tests pass untouched.
- [ ] **Step 2–4:** FAIL → implement → PASS (`cargo test -p fluxer-media-proxy`).
- [ ] **Step 5: Commit** `feat(media-proxy): nameplates and cosmetic fonts`.

### Task 5: Tables, columns, rows and repositories

**Phase:** S · **Depends on:** 1 · **Repo:** server

**Files:**
- Modify: `tools/dev/cassandra_target_schema.json` (spec §5.1, verbatim), `fluxer_api/src/api/Tables.ts` (`defineTable` per table), `fluxer_api/src/api/database/types/GuildTypes.ts` (`GUILD_MEMBER_COLUMNS` gains `nameplate_id`, `nameplate_hash`, `nameplate_source_guild_id`, `name_font_id`, `name_font_hash`; guild row gains `nameplate_blocklist`), the `GuildMember` and `Guild` models and their row mappers
- Create: `fluxer_api/src/api/database/types/CosmeticsTypes.ts`, `fluxer_api/src/api/cosmetics/NameplateRepository.ts`, `fluxer_api/src/api/cosmetics/CosmeticFontRepository.ts`
- Test: `fluxer_api/src/api/cosmetics/tests/CosmeticsRepository.test.ts`, `fluxer_api/src/api/database/tests/CosmeticsPostgresKvPlan.test.ts`

**Produces:**
- `NameplateRepository`: `create(row: NameplateRow): Promise<void>` (writes `guild_nameplates` and `guild_nameplates_by_id`), `getById(id: bigint): Promise<NameplateByIdRow | null>`, `listByGuild(guildId: bigint): Promise<NameplateRow[]>`, `rename(guildId, id, name)`, `markUnavailable(guildId, id)`, `delete(guildId, id)`, `addWearer(id, guildId, userId)`, `removeWearer(id, guildId, userId)`, `listWearers(id, afterKey?: WearerKey, limit = 100): Promise<WearerRow[]>`, `countWearers(id): Promise<number>`.
- `CosmeticFontRepository`: `create(row: CosmeticFontRow)`, `get(fontId)`, `list(): Promise<CosmeticFontRow[]>` (scope 0), `update(fontId, meta)`, `delete(fontId)`, and the `font_wearers` triple (`addWearer`, `removeWearer`, `listWearers`).
- `GuildMemberRow` fields `nameplateId`, `nameplateHash`, `nameplateSourceGuildId`, `nameFontId`, `nameFontHash`; `GuildRow.nameplateBlocklist: Set<bigint>`.

- [ ] **Step 1: Failing tests.**
  - `cosmetics_queries_are_planned_by_postgres_kv`: every prepared query of both repositories and of the new member/guild columns goes through `buildCandidatePlan` without throwing and plans as a key or range read (as `PostgresKvQueryPlan.test.ts` does).
  - `nameplate_rows_round_trip_in_both_tables`.
  - `wearers_page_by_100`: 250 wearers come back in three pages, no repeats.
  - `nick_and_role_changes_keep_cosmetics` (**Review Focus 1**): a member row with all five cosmetics fields; change the nickname, then the roles, then a timeout, through the existing services; the five fields are unchanged after each.
  - `blocklist_set_round_trips`.
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5: Commit** `feat(cosmetics): tables, member columns and repositories`.

### Task 6: The banner pipeline

**Phase:** S · **Depends on:** 1 · **Repo:** server

**Files:**
- Create: `fluxer_api/src/api/cosmetics/NameplateImageService.ts`
- Test: `fluxer_api/src/api/cosmetics/tests/NameplateImageService.test.ts` (inputs generated in the test with `sharp`: no binary fixtures)

**Produces:** `NameplateImageService.prepare(dataUri: string, maxUploadBytes: number): Promise<PreparedNameplate>` with `PreparedNameplate = {bytes: Buffer, hash: string, animated: boolean, sizeBytes: number}` (`hash` is `md5[0..8]`, `a_`-prefixed when animated); `upload(nameplateId: bigint, prepared: PreparedNameplate): Promise<void>` (to `nameplates/{id}/{digest}` in the CDN bucket); `deleteMedia(nameplateId: bigint, hash: string)`. Validation goes through `decodeValidatedImage(…, 'nameplate')`, banned hashes and the hash scan, then `sharp(buf, {animated: true})`.

- [ ] **Step 1: Failing tests.**
  - `static_png_becomes_640x128_webp`: a 1000×300 PNG → WebP, exactly 640×128, not animated, no EXIF/XMP.
  - `animated_gif_stays_animated_webp`: a 10-frame GIF → animated WebP 640×128, hash starts with `a_`.
  - `cover_crop_is_centred`: a 1280×128 source whose middle third is red → the output's centre column is red, its edges are not.
  - `refuses_small_source`: 319×64 and 320×63 → `INVALID_IMAGE_FORMAT`.
  - `refuses_avif_heic_jxl_svg`.
  - `refuses_oversize_upload`: one byte over `nameplate_upload_max_size`.
  - `refuses_151_frames_and_8001_ms`: both refused, never truncated.
  - `refuses_too_large_after_conversion`: a noise animation whose WebP exceeds 1.5 MiB → the "too large after conversion" error.
  - `nsfw_is_refused_at_upload`: a media-proxy stub returning an explicit verdict → refused.
  - `banned_hash_is_refused`.
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5: Commit** `feat(cosmetics): banner upload validation and 640x128 WebP`.

### Task 7: The font validator

**Phase:** S · **Depends on:** 1 · **Repo:** server

**Files:**
- Create: `fluxer_api/src/api/cosmetics/FontValidator.ts` (an sfnt table-directory reader, about 200 lines, no dependency), `fluxer_api/src/api/cosmetics/tests/fonts/{valid.ttf,valid.otf,OFL.txt,README.md}` (the same OFL subsets as the client's, Decision 12), `fluxer_api/src/api/cosmetics/tests/fonts/corpus.ts` (the generator)
- Test: `fluxer_api/src/api/cosmetics/tests/FontValidator.test.ts`

**Produces:** `validateFont(bytes: Buffer, existingFamilies: ReadonlyArray<string>): FontValidation` with `FontValidation = {ok: true, family: string, format: 'ttf' | 'otf', numGlyphs: number} | {ok: false, reason: FontReasonCode}`.

- [ ] **Step 1: Failing tests.**
  - `accepts_valid_ttf_and_otf`: family read from name id 16, else 1.
  - One test per rule, each from a mutation of `valid.ttf`: `refuses_woff_woff2_ttcf` (magic), `refuses_over_1_mib`, `refuses_5_and_49_tables`, `refuses_table_past_end`, `refuses_overlapping_tables`, `refuses_each_missing_required_table` (one case per table), `refuses_each_forbidden_table` (one case per tag of Global Constraints), `refuses_20001_glyphs`, `refuses_family_of_65_chars_or_unprintable`, `refuses_fluxer_sans_and_fluxer_mono` (any case), `refuses_duplicate_family`, `refuses_restricted_embedding` (`fsType` `0x0002`).
  - `font_validator_refuses_the_corpus` (**Review Focus 3**): `corpus.ts` yields 2,000 seeded mutants of both valid files (truncation at every table boundary, random byte flips in the directory, offsets and lengths set to `0xFFFFFFFF`, counts set to 0 and 65,535, duplicated tags). Each returns a result (no throw) in under 50 ms; every mutant that breaks a rule is refused with that rule's code.
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5: Commit** `feat(cosmetics): sfnt font validator`.

### Task 8: Community banner routes and `GUILD_NAMEPLATES_UPDATE`

**Phase:** S · **Depends on:** 5, 6 · **Repo:** server

**Files:**
- Create: `fluxer_api/src/api/cosmetics/{CosmeticsController,CosmeticsService,CosmeticsMappers}.ts`, `packages/schema/src/domains/cosmetics/CosmeticsSchemas.ts` (`NameplateResponse`, `NameplateCreateRequest`, `NameplateUpdateRequest`)
- Modify: the router registration, `openapi.json`
- Test: `fluxer_api/src/api/cosmetics/tests/GuildNameplateRoutes.test.ts`

**Produces:** `CosmeticsService.listGuildNameplates(guildId, viewerId): Promise<NameplateResponse[]>` (with `user` and `worn_by`), `createGuildNameplate(guildId, userId, body)`, `renameGuildNameplate(guildId, id, userId, name)`, `deleteGuildNameplate(guildId, id, actor: Actor)` (marks unavailable, deletes rows and media; Task 10 adds the wearer clearing), `dispatchGuildNameplatesUpdate(guildId)`. Permissions as soundboard: `CREATE_EXPRESSIONS` to create, the creator with `CREATE_EXPRESSIONS` or `MANAGE_EXPRESSIONS` to rename and delete (`ContentHelpers.checkModifyExpressionPermission`).

- [ ] **Step 1: Failing tests.**
  - `member_lists_banners_with_creator_and_worn_by`; `non_member_gets_unknown_guild`.
  - `create_needs_create_expressions`; `creator_renames_own`; `manage_expressions_renames_others`; `plain_member_cannot_rename_others` (`MISSING_PERMISSIONS`).
  - `name_must_be_2_to_32_chars`.
  - `twenty_first_banner_is_max_guild_nameplates` (default limit 20).
  - `patch_cannot_change_the_image`: an `image` key in PATCH is `INVALID_FORM_BODY`.
  - `create_rename_delete_write_audit_133_134_135`.
  - `nameplates_event_goes_only_to_the_owning_guild` (**Review Focus 2**): after create, rename and delete, exactly one `GUILD_NAMEPLATES_UPDATE` per change, dispatched to that guild only, with the full list.
  - `upload_rate_limit_is_10_per_10_min`.
- [ ] **Step 2–4:** FAIL → implement → PASS; `pnpm openapi:validate`.
- [ ] **Step 5: Commit** `feat(cosmetics): community banner routes and event`.

### Task 9: The member key, wearing and the moderator reset

**Phase:** S · **Depends on:** 5, 8 · **Repo:** server

**Files:**
- Create: `fluxer_api/src/api/cosmetics/WearCheck.ts`
- Modify: `fluxer_api/src/api/guild/GuildModel.ts` (`mapMemberFields` adds `cosmetics`), `packages/schema/src/domains/guild/GuildMemberSchemas.ts` (optional `cosmetics`), `CosmeticsController`/`CosmeticsService` (the two routes), `openapi.json`
- Test: `fluxer_api/src/api/cosmetics/tests/MemberCosmetics.test.ts`

**Interfaces:**
- Consumes: `NameplateRepository.getById`, `addWearer`/`removeWearer` (Task 5); `CosmeticFontRepository.get` (Task 5).
- Produces: `checkWear(userId: bigint, targetGuildId: bigint, choice: CosmeticsChoice): Promise<WearOutcome>` with `CosmeticsChoice = {nameplateId?: bigint | null, nameFontId?: bigint | null}` and `WearOutcome = {ok: true, nameplate?: NameplateByIdRow | null, font?: CosmeticFontRow | null} | {ok: false, error: 'UNKNOWN_NAMEPLATE' | 'UNKNOWN_COSMETIC_FONT' | 'NAMEPLATE_BLOCKED_IN_GUILD' | 'MISSING_PERMISSIONS'}` (`MISSING_PERMISSIONS` when `feature_member_cosmetics` is 0, Decision 15) (spec §5.4 steps 1–5); `applyCosmetics(userId, guildId, choice, outcome): Promise<GuildMemberResponse>` (writes the member row and the wearer indexes, dispatches `GUILD_MEMBER_UPDATE`); `resetCosmetics(guildId, userId, actorId, parts: {nameplate: boolean, nameFont: boolean})`.

- [ ] **Step 1: Failing tests.**
  - `member_without_cosmetics_has_no_key`; `member_with_a_banner_has_id_and_asset_only`; `member_with_a_font_has_id_asset_format_family`.
  - `no_payload_names_the_source_guild` (**Review Focus 2**): a private community's banner worn in another community. The member object in READY, the member list, `GUILD_MEMBER_ADD`, `GUILD_MEMBER_UPDATE` and the PUT response, serialised, contain neither the source guild's id nor its name.
  - `omitted_field_is_unchanged_null_clears`.
  - `wearing_a_community_banner_needs_source_membership`; `non_member_wear_is_unknown_nameplate_not_forbidden` (**Review Focus 2**): the error body is byte-identical to a nonexistent id's.
  - `blocked_banner_is_403_nameplate_blocked_in_guild`; `unknown_font_is_404`; `feature_member_cosmetics_0_refuses_and_hides`: with the user limit at 0 the PUT is refused and `mapMemberFields` omits the key.
  - `reset_needs_manage_nicknames`; `reset_writes_member_update_audit_with_changes`.
  - `me_cosmetics_rate_limit_is_10_per_60_s`.
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5: Commit** `feat(cosmetics): member key, wearing, moderator reset`.

### Task 10: The clearing jobs

**Phase:** S · **Depends on:** 9 · **Repo:** server

**Goal:** spec §5.6, every row of its table, each with its own test.

**Files:**
- Create: `fluxer_api/src/api/cosmetics/CosmeticsCleanup.ts`, `fluxer_api/src/api/worker/tasks/ClearNameplateWearers.ts`
- Modify: `guild/services/member/GuildMemberOperationsService.ts` and `GuildModerationService.ts` (leave, kick, ban enqueue a job), `guild/services/content/ExpressionAssetPurger.ts` (guild purge), `CosmeticsService.deleteGuildNameplate` (enqueue before deleting media), the worker task registry
- Test: `fluxer_api/src/api/cosmetics/tests/CosmeticsCleanup.test.ts`

**Produces:** `enqueueClear(job: ClearJob): Promise<void>` with `ClearJob = {kind: 'source_left', userId, sourceGuildId} | {kind: 'nameplate_deleted', nameplateId} | {kind: 'blocked', guildId, nameplateId} | {kind: 'font_deleted', fontId}`; the worker clears in batches of 100 and dispatches one `GUILD_MEMBER_UPDATE` per affected membership.

- [ ] **Step 1: Failing tests.**
  - `leaving_source_clears_every_membership_with_that_source` (and `kick_…`, `ban_…`): other memberships and other sources untouched.
  - `deleting_a_banner_clears_every_wearer_then_the_media`.
  - `deleting_a_guild_deletes_its_banners_and_clears_wearers`.
  - `blocking_clears_wearers_in_that_guild_only`.
  - `deleting_a_font_clears_every_wearer`.
  - `leaving_the_wearing_guild_leaves_nothing_behind`: no `nameplate_wearers`/`font_wearers` row for that membership.
  - `rejoin_starts_without_cosmetics` (**Review Focus 1**).
  - `wear_after_delete_is_unknown_nameplate` (**Review Focus 4**): a PUT racing the deletion (unavailable set first) is refused; no wearer row remains.
  - `clearing_batches_by_100`: 250 wearers → 3 batches, 250 dispatches.
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5: Commit** `feat(cosmetics): clear wearers on leave, delete, block`.

### Task 11: The blocklist and "set everywhere"

**Phase:** S · **Depends on:** 10 · **Repo:** server

**Files:**
- Create: `fluxer_api/src/api/worker/tasks/ApplyCosmeticsEverywhere.ts`
- Modify: `CosmeticsController`/`CosmeticsService` (`GET|PUT /guilds/{g}/nameplate-blocklist`, `PUT /users/@me/cosmetics/everywhere`), `openapi.json`
- Test: `fluxer_api/src/api/cosmetics/tests/{NameplateBlocklist,CosmeticsEverywhere}.test.ts`

- [ ] **Step 1: Failing tests.**
  - `blocklist_needs_manage_guild`; `blocklist_max_200`; `blocklist_put_writes_guild_update_audit`; `blocklist_put_enqueues_clear_for_new_ids_only`.
  - `block_during_clearing_leaves_no_wearer` (**Review Focus 4**): a wear accepted between the PUT and the job's run is cleared by the job.
  - `everywhere_answers_guild_and_skipped_counts` (Decision 7): 5 guilds, 2 block the banner → `202 {guild_count: 3, skipped_count: 2}`.
  - `everywhere_null_removes_everywhere`; `everywhere_does_not_apply_to_guilds_joined_later` (Q5).
  - `everywhere_job_rechecks_each_guild_before_writing` (**Review Focus 4**): the user leaves the source community after the 202 and before the job runs → no membership gets the banner.
  - `everywhere_rate_limit_is_2_per_10_min`.
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5: Commit** `feat(cosmetics): blocklist and set everywhere`.

### Task 12: Admin routes and the catalogue

**Phase:** S · **Depends on:** 7, 8, 10 · **Repo:** server

**Files:**
- Create: `fluxer_api/src/api/admin/controllers/CosmeticsAdminController.ts`, `fluxer_api/src/api/admin/services/AdminCosmeticsService.ts`
- Modify: `CosmeticsController` (`GET /cosmetics/catalogue`), the admin router, `openapi.json`, `fluxer_admin/openapi-admin.json` if the admin crate vendors it
- Test: `fluxer_api/src/api/admin/tests/CosmeticsAdmin.test.ts`, `fluxer_api/src/api/cosmetics/tests/Catalogue.test.ts`

- [ ] **Step 1: Failing tests.**
  - `catalogue_lists_instance_banners_fonts_and_limits`: `{nameplates, fonts, limits: {max_guild_nameplates: 20, upload_max_bytes: 4194304}}`; instance banners have `guild_id: null` and no `worn_by`.
  - `admin_routes_need_their_acl` (one case per route and ACL of spec §5.4); `session_token_with_admin_authenticate_works`.
  - `admin_writes_are_recorded`.
  - `two_hundred_first_instance_banner_is_refused`; `twenty_fifth_font_is_max_instance_fonts`.
  - `font_upload_runs_the_validator_with_existing_families`; `font_upload_needs_licence_url_attribution`; `font_stored_verbatim_as_ttf_or_otf`.
  - `font_patch_changes_metadata_only`; `font_delete_enqueues_clear`.
  - `admin_lists_and_deletes_any_guild_banner_under_asset_purge`: delete clears wearers (Task 10's job).
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5: Commit** `feat(cosmetics): admin routes and catalogue`.

### Task 13: `fluxer_admin` "Cosmetics" page and the guild Banners tab

**Phase:** S · **Depends on:** 12 · **Repo:** server (`fluxer_admin`, Rust)

**Goal:** spec §5.8 "Server admin panel", modelled on `routes/badges.rs` and `templates/pages/badges.rs`.

**Files:**
- Create: `fluxer_admin/src/routes/cosmetics.rs`, `fluxer_admin/src/templates/pages/cosmetics.rs`, `fluxer_admin/src/templates/pages/guild_detail_tabs/banners.rs`, `fluxer_admin/src/api/cosmetics.rs`
- Modify: the router, `templates/layout_sidebar_nav.rs` (entry shown with `cosmetics:list`), `routes/guild_tabs.rs` (tab shown with `asset:purge`)
- Test: tests beside the badges page's (rendering with a stub API)

- [ ] **Step 1: Failing tests.**
  - `cosmetics_page_lists_banners_with_preview_and_worn_by`; `cosmetics_page_lists_fonts_with_sample_family_licence`. The sample text is drawn with `@font-face` from the font's media URL; the page's CSP allows only the media host.
  - `upload_forms_post_data_uris`; `delete_buttons_need_their_acl`.
  - `guild_banners_tab_lists_and_deletes_under_asset_purge`.
  - `nav_entry_hidden_without_cosmetics_list`.
- [ ] **Step 2–4:** FAIL → implement → PASS (`cargo test -p fluxer_admin`; `cargo clippy -p fluxer_admin -- -D warnings`).
- [ ] **Step 5: Commit** `feat(admin): cosmetics page and guild banners tab`.

### Task 14: CI builds the admin image; the moving tag stays on `main`

**Phase:** S · **Depends on:** — · **Repo:** server (`.forgejo/`)

**Files:**
- Modify: `.forgejo/workflows/build-images.yaml`: `admin` in `ALL_IMAGES` and the `case` (`fluxer_admin/Dockerfile`); push `:soundboard` only when `GITHUB_REF == refs/heads/main` (Decision 2)
- Create: `.forgejo/k8s-changes-member-cosmetics.patch` against `~/projects/fluxer` (not applied): `scripts/pin-images.sh` moves `admin` from `UPSTREAM_IMAGES` to `FORK_IMAGES`; `k8s/50-core.yaml:307` becomes `registry.forked.io/charles/fluxer-admin:<tag>`; dry-run checked with `patch -p1 --dry-run` on a copy of the manifests, never on the originals
- Test: `.forgejo/tests/build_images_workflow.test.sh` (a text check run in the PR, like the client's workflow tests)

- [ ] **Step 1: Failing test.**
  - `admin_is_built`: the workflow's image list and `case` contain `admin` with `fluxer_admin/Dockerfile`.
  - `moving_tag_only_on_main`: every `:soundboard` tag and push sits under the `refs/heads/main` condition.
  - `patch_applies_to_a_copy`: `patch -p1 --dry-run` succeeds on a copy of the current `~/projects/fluxer` (no `secrets/` read or copied).
- [ ] **Step 2–4:** FAIL → implement → PASS. **Do not dispatch the workflow in this task.**
- [ ] **Step 5: Commit** `ci: build the admin image; moving tag only from main`.

### Task 15: Server finish: OpenAPI, docs, images, deploy step for Charles

**Phase:** S · **Depends on:** 2, 4, 11, 12, 13, 14 · **Repo:** server

**Files:**
- Modify: `fluxer_api/src/api/openapi/openapi.json` (regenerated once more on the merged branch), `fluxer_docs` (routes, member key, event, capability), `.forgejo/SYNC-NOTES.md` (audit numbers 133–135 to re-check on every upstream sync)
- Create: `.forgejo/DEPLOY-member-cosmetics.md`

- [ ] **Step 1: Whole-branch checks.** On `feature/member-cosmetics`: every vitest file under `cosmetics/`, `admin/tests/CosmeticsAdmin.test.ts`, `instance/tests/*`; the neighbouring suites (`guild/soundboard/tests`, `guild/tests`, `database/*PostgresKv*`); `pnpm typecheck`, `pnpm lint`, `pnpm openapi:validate`; gateway `rebar3 eunit`; `cargo test -p fluxer-media-proxy`; `cargo test -p fluxer_admin`.
  - `every_spec_route_is_in_openapi`: a test that lists spec §5.4's routes and finds each in `openapi.json`.
- [ ] **Step 2: Full server review.** A fresh reviewer reads the branch against spec §5 and §6 and checks every Review Focus test named in Tasks 5–11. Findings are PR comments; anything deferred becomes a `follow-up` issue.
- [ ] **Step 3: Images.** Dispatch `build-images.yaml` on `feature/member-cosmetics` (`workflow_dispatch`, all images). Record the tag `2026.1120.185209-sb.<sha9>` and the five image digests in the PR. If the run dies at bootstrap with an empty log, re-dispatch once (a known quirk of this runner).
- [ ] **Step 4: `DEPLOY-member-cosmetics.md`**, for Charles, nothing done by the agent:
  1. Merge `feature/member-cosmetics` into `main` (or deploy the branch tag above).
  2. In `~/projects/fluxer`: `patch -p1 < <fork>/.forgejo/k8s-changes-member-cosmetics.patch`, then `scripts/pin-images.sh <tag>`.
  3. `kubectl apply -f k8s/50-core.yaml` (not `scripts/apply.sh`, which regenerates secrets), then `scripts/upgrade.sh`.
  4. No DDL: production is Postgres KV (Decision 3). No secrets change.
  5. Check on the admin panel's limit page that `max_guild_nameplates`, `nameplate_upload_max_size` and `feature_member_cosmetics` show their defaults, the Cosmetics page opens, and `/.well-known/fluxer` has `features.member_cosmetics: true`.
  6. Rollback: the previous tag `2026.1120.185209-sb.a654f1286` and the previous admin digest; the extra fields are ignored by old code.
- [ ] **Step 5:** open the PR `feature/member-cosmetics` → `main` on `charles/fluxer`, titled `Member cosmetics (server half)`, linking every server issue. **Stop there: merge and deploy are Charles's.**
- [ ] **Commit** `docs(cosmetics): OpenAPI, docs and the deploy step`.

---

## Phase D — client protocol, API, devserver

Every client task: branch from `origin/cosmetics` (Global Constraints), PR into `cosmetics`.

### Task 16: `fluxer-proto` cosmetics types and the vendored OpenAPI

**Phase:** D · **Depends on:** 15 · **Crates:** `fluxer-proto`

**Files:**
- Modify: `spec/openapi.json` (`cargo xtask vendor-spec --from ~/src/fluxer-activities/fluxer_api/src/api/openapi/openapi.json` at the Task 15 commit; `spec/SOURCE` names that commit), `src/models/guild.rs` (`GuildMember.cosmetics`), `src/models/instance.rs` (`features.member_cosmetics`), `src/gateway/events.rs` (`DispatchEvent::GuildNameplatesUpdate`), `src/models/mod.rs`, README
- Create: `src/models/cosmetics.rs`, `fixtures/cosmetics/{member_with_cosmetics.json,member_garbage_cosmetics.json,catalogue.json,guild_nameplates.json,guild_nameplates_update.json,everywhere_accepted.json,blocklist.json}`
- Test: `crates/fluxer-proto/tests/cosmetics.rs`

**Produces:**
```rust
pub struct AssetHash(String);            // ^(a_)?[0-9a-f]{8,32}$; is_animated(); still() -> &str
pub enum FontFormat { Ttf, Otf }
pub struct NameplateRef { pub id: Snowflake, pub asset: AssetHash }
pub struct NameFontRef { pub id: Snowflake, pub asset: AssetHash, pub format: FontFormat, pub family: FontFamily }
pub struct FontFamily(String);           // printable, 1..=64 chars
pub struct MemberCosmetics { pub nameplate: Option<NameplateRef>, pub name_font: Option<NameFontRef> }
pub struct Nameplate { pub id: Snowflake, pub guild_id: Option<Snowflake>, pub name: String, pub asset: AssetHash, pub animated: bool, pub user: Option<UserPartial>, pub worn_by: Option<u32> }
pub struct CosmeticFont { pub id: Snowflake, pub display_name: String, pub family: FontFamily, pub asset: AssetHash, pub format: FontFormat, pub licence: String, pub licence_url: String, pub attribution: String }
pub struct CosmeticsCatalogue { pub nameplates: Vec<Nameplate>, pub fonts: Vec<CosmeticFont>, pub limits: CatalogueLimits }
pub struct CatalogueLimits { pub max_guild_nameplates: u32, pub upload_max_bytes: u64 }
pub struct SetCosmetics { pub nameplate_id: Patch<Snowflake>, pub name_font_id: Patch<Snowflake> } // Patch::{Keep, Clear, Set(T)}: omitted / null / value
pub struct EverywhereAccepted { pub guild_count: u32, pub skipped_count: u32 }
pub struct ResetCosmetics { pub nameplate: bool, pub name_font: bool }
pub struct NameplateBlocklist { pub nameplate_ids: Vec<Snowflake> }
pub struct NameplateCreate { pub name: String, pub image: String }
pub struct NameplateRename { pub name: String }
pub struct GuildNameplatesUpdate { pub guild_id: Snowflake, pub nameplates: Vec<Nameplate> }
```
`GuildMember.cosmetics: Option<MemberCosmetics>` and `WellKnownFeatures.member_cosmetics: bool` (absent = false), all lenient (`crate::lenient`).

- [ ] **Step 1: Failing tests.**
  - `member_with_cosmetics_parses`; `member_without_key_has_none`.
  - `garbage_cosmetics_become_none_without_failing_the_member`: in `member_garbage_cosmetics.json`, the asset is `"../../x"`, `"a_1f2e?x=1"`, `"https://evil.example/a.webp"`, 33 hex chars; the format is `"woff2"`; the family is 65 chars or has a control char; `cosmetics` is a string. The member parses; each bad part is `None`.
  - `patch_serialises_omitted_null_value`: `Keep` omits the key, `Clear` writes `null`, `Set` the id as a string.
  - `catalogue_and_event_round_trip`; `well_known_member_cosmetics_absent_is_false`.
  - `no_deny_unknown_fields_on_member`: an extra unknown key in `cosmetics` is ignored.
- [ ] **Step 2–4:** FAIL → implement → PASS → gate. **No existing golden changes.**
- [ ] **Step 5: Commit** `feat(proto): member cosmetics types`.

### Task 17: `fluxer-api` cosmetics calls

**Phase:** D · **Depends on:** 16 · **Crates:** `fluxer-api`

**Files:** Create `crates/fluxer-api/src/cosmetics.rs`; modify `src/lib.rs`, README. Test: `crates/fluxer-api/tests/cosmetics.rs` (wiremock-style, as the soundboard's).

**Produces:** on `Client`: `cosmetics_catalogue() -> Result<CosmeticsCatalogue>`, `guild_nameplates(guild) -> Result<Vec<Nameplate>>`, `create_guild_nameplate(guild, &NameplateCreate) -> Result<Nameplate>`, `rename_guild_nameplate(guild, id, &NameplateRename) -> Result<Nameplate>`, `delete_guild_nameplate(guild, id) -> Result<()>`, `set_member_cosmetics(guild, &SetCosmetics) -> Result<GuildMember>`, `set_cosmetics_everywhere(&SetCosmetics) -> Result<EverywhereAccepted>`, `reset_member_cosmetics(guild, user, &ResetCosmetics) -> Result<()>`, `nameplate_blocklist(guild) -> Result<NameplateBlocklist>`, `set_nameplate_blocklist(guild, &NameplateBlocklist) -> Result<NameplateBlocklist>`. The image data URI is built by the caller (`admin_rt::image_data_uri`).

- [ ] **Step 1: Failing tests.** One per call: method, path and body exactly as spec §5.4; `everywhere_expects_202`; `blocked_error_maps_to_code` (`NAMEPLATE_BLOCKED_IN_GUILD` surfaces as `ApiError::Http { code: Some(..) }`).
- [ ] **Step 2–4:** FAIL → implement → PASS → gate.
- [ ] **Step 5: Commit** `feat(api): member cosmetics calls`.

### Task 18: `fluxer-devserver` cosmetics routes, fields, scenarios, pictures and fonts

**Phase:** D · **Depends on:** 16 · **Crates:** `fluxer-devserver`

**Goal:** spec §9 "Each half can be tested alone": the whole client feature runs with `cargo run -p fluxer -- --devserver --scenario cosmetics`.

**Files:**
- Create: `src/cosmetics.rs` (in-memory catalogue, per-guild banners, choices, blocklists; the routes of Task 17; the wear check with the same errors), `fixtures/scenarios/{cosmetics.toml,cosmetics_unsupported.toml,cosmetics_large.toml}`, `fixtures/cosmetics/scenario/*.json`, `fixtures/fonts/{cosmetics-sans.ttf,cosmetics-serif.otf,OFL.txt,README.md}` (Decision 12), `fixtures/media/nameplate_sample.webp`
- Modify: `src/http.rs` (routes; media paths `nameplates/{id}/{hash}.webp` and `cosmetic-fonts/{id}/{hash}.{ttf,otf}`), `src/images.rs` (`pub fn nameplate_frames(id: Snowflake, animated: bool) -> Vec<RgbaImage>`, 640×128, 12 frames when animated), `src/scenario.rs` (`[cosmetics] advertised`, script step `nameplates_update`), the well-known and READY builders, `src/member_list.rs` (items carry `cosmetics`), README
- Test: `crates/fluxer-devserver/tests/cosmetics.rs`

Scenarios:
- `cosmetics`: advertised; three instance banners (one animated), two fonts (sans, serif); the second guild owns two banners; ada wears an instance banner and the sans font, relay a community banner, an offline member a banner, a playing member (#1413) a banner; one member's name has `é` (fallback); a script step sends `GUILD_NAMEPLATES_UPDATE`.
- `cosmetics_unsupported`: no `member_cosmetics` in well-known or READY, every cosmetics route answers 404 `NOT_FOUND` (as upstream), members carry no key.
- `cosmetics_large`: 1,000 members, 200 of them with distinct banners.

- [ ] **Step 1: Failing tests.**
  - `cosmetics_scenario_advertises_in_well_known_and_ready`; `unsupported_scenario_advertises_nothing`.
  - `routes_answer_as_the_server`: the Task 17 calls against the devserver; `non_member_wear_is_unknown_nameplate`; `blocked_wear_is_403`.
  - `media_serves_still_and_animated_banners_and_fonts` (content types as Task 4).
  - `large_scenario_has_1000_members_200_banners`.
  - `existing_scenarios_unchanged`: every existing scenario's READY and member list are byte-identical to before.
- [ ] **Step 2–4:** FAIL → implement → PASS → gate. **No existing golden changes.**
- [ ] **Step 5: Commit** `feat(devserver): member cosmetics`.

---

## Phase C — client core

### Task 19: `fluxer-core` the capability flag

**Phase:** C · **Depends on:** 16, 18 · **Crates:** `fluxer-core`

**Goal:** Charles's rule (Global Constraints). Mirrors `presence_activities`.

**Files:** Modify `crates/fluxer-core/src/session.rs` (`pub member_cosmetics: bool`), README. Test: `crates/fluxer-core/tests/cosmetics_capability.rs`.

**Produces:** `Session::member_cosmetics: bool`; `App::cosmetics_supported(&self) -> bool`. Every later core task gates its effects on it.

- [ ] **Step 1: Failing tests.**
  - `discovery_sets_the_flag`; `ready_replaces_it`; `ready_without_gateway_features_says_no`; `logout_clears_it`.
  - `two_accounts_keep_their_own_flag`: through `Client`, a supported and an unsupported account.
  - `no_cosmetics_request_without_capability`: an unsupported store fed READY, guild selection, member list sync, Settings → Profile open, the guild menu, a member menu and community settings emits no `Effect::Api` whose `ApiRequest` is a cosmetics variant (the test enumerates every cosmetics variant through `ApiRequest::is_cosmetics()`, added here and kept current by Tasks 20–21).
- [ ] **Step 2–4:** FAIL → implement → PASS → gate.
- [ ] **Step 5: Commit** `feat(core): member cosmetics capability, no probe`.

### Task 20: `fluxer-core` the cosmetics store

**Phase:** C · **Depends on:** 17, 19 · **Crates:** `fluxer-core`

**Files:** Create `crates/fluxer-core/src/cosmetics/{mod.rs,catalogue.rs,guild_lists.rs}`; modify `app.rs` (`pub cosmetics: Cosmetics`), `event.rs`, `effect.rs` (`ApiRequest::{CosmeticsCatalogue, GuildNameplates(Snowflake)}`, `ApiResult::{CosmeticsCatalogue(..), GuildNameplates{..}}`), `media_urls.rs`, README. Test: `crates/fluxer-core/tests/cosmetics_store.rs`.

**Produces:**
- `Cosmetics { catalogue: CatalogueState, guild_lists: HashMap<Snowflake, GuildNameplates>, last_unknown_font_fetch: Option<Timestamp> }`, `CatalogueState::{NotLoaded, Loading, Loaded(CosmeticsCatalogue)}`.
- `media_urls::nameplate_still(endpoints: &Endpoints, plate: &NameplateRef, size: u32) -> Option<Url>`, `nameplate_animated(…) -> Option<Url>`, `cosmetic_font(endpoints: &Endpoints, font: &NameFontRef) -> Option<Url>`. All built from `endpoints.media` only; `None` when the media endpoint is missing.
- `UserAction::OpenCosmeticsPicker(Snowflake /*guild*/)` → fetches the catalogue and the guild lists (Decision 10).

- [ ] **Step 1: Failing tests.**
  - `catalogue_fetched_at_ready_when_supported`; `not_fetched_when_unsupported`.
  - `picker_open_fetches_each_guild_once_four_in_flight`.
  - `nameplates_update_replaces_the_guild_list`.
  - `unknown_font_refetches_at_most_once_a_minute` (`Machine.clock`, Decision 11).
  - `urls_use_the_media_endpoint_only`: still `…/nameplates/{id}/1f2e3d4c.webp?size=…`; animated `…/a_1f2e3d4c.webp?size=…&animated=true`; font `…/cosmetic-fonts/{id}/9a8b7c6d.ttf`; with the instance and media on different hosts, the URL's origin is the media one.
- [ ] **Step 2–4:** FAIL → implement → PASS → gate.
- [ ] **Step 5: Commit** `feat(core): cosmetics catalogue and community banner lists`.

### Task 21: `fluxer-core` cosmetics actions, permissions and errors

**Phase:** C · **Depends on:** 20 · **Crates:** `fluxer-core`

**Files:** Create `crates/fluxer-core/src/cosmetics/actions.rs`; modify `event.rs`, `effect.rs`, `admin/guild.rs` (`GuildTab::Banners` appended), README. Test: `crates/fluxer-core/tests/cosmetics_actions.rs`.

**Produces:** `UserAction::{SaveCosmetics { guild, choice: SetCosmetics }, CosmeticsEverywhere(SetCosmetics), UploadNameplate { guild, name, file: FileRef }, RenameNameplate { guild, id, name }, DeleteNameplate { guild, id }, ResetMemberCosmetics { guild, user }, BlockNameplateHere { guild, nameplate }, SetNameplateBlocklist { guild, ids: Vec<Snowflake> }}`; `cosmetics::permissions::{can_upload(app, guild) -> bool, can_edit(app, guild, &Nameplate) -> bool, can_reset(app, guild) -> bool, can_block(app, guild) -> bool}` (spec §5.8, §6.3); `cosmetics::PickerOutcome { saved: bool, error: Option<CosmeticsError> }` with `CosmeticsError::{Blocked, Unknown, RateLimited, Other(String)}`; the everywhere result `EverywhereResult { applied: u32, skipped: u32 }`.

- [ ] **Step 1: Failing tests.**
  - One per action: the `ApiRequest` emitted, and nothing when unsupported.
  - `permissions_match_spec`: upload with `CREATE_EXPRESSIONS`; edit own with `CREATE_EXPRESSIONS`, others' with `MANAGE_EXPRESSIONS`; reset with `MANAGE_NICKNAMES`; block with `MANAGE_GUILD`.
  - `blocked_save_says_the_community_blocks_it`: `NAMEPLATE_BLOCKED_IN_GUILD` → `CosmeticsError::Blocked`.
  - `everywhere_reports_applied_and_skipped`.
  - `block_here_appends_to_the_blocklist_and_puts_it`.
  - `banners_tab_needs_create_or_manage_expressions_and_capability`.
- [ ] **Step 2–4:** FAIL → implement → PASS → gate.
- [ ] **Step 5: Commit** `feat(core): cosmetics actions and permissions`.

### Task 22: `fluxer-core` cosmetics selectors

**Phase:** C · **Depends on:** 20 · **Crates:** `fluxer-core`

**Files:** Create `crates/fluxer-core/src/selectors/cosmetics.rs`; modify `selectors/mod.rs`, `selectors/members.rs` (each member row carries `RowCosmetics`), README. Test: `crates/fluxer-core/tests/cosmetics_selectors.rs`.

**Produces:**
- `RowCosmetics { banner: Option<RowBanner>, font: Option<RowFont> }`; `RowBanner { still: Url, animated: Option<Url> }`; `RowFont { family: String, url: Url, hash: String, format: FontFormat }`. `members::member_list` fills it, or leaves it `None` when `show_member_name_styles` (Task 23) is off.
- `picker_banners(app, guild) -> Vec<PickerSection>`: `PickerSection { title: PickerTitle, items: Vec<PickerItem> }`, `PickerTitle::{None, Instance, Community { guild: Snowflake, name: String }}`, sections "None", "Instance", then one per community in rail order with banners (spec §5.8).
- `picker_fonts(app) -> Vec<FontOption>`: `FontOption { id: Option<Snowflake>, display_name: String, licence_line: String }`, "Default" first.
- `banners_tab(app, guild) -> BannersTab { rows: Vec<BannerRow>, count: u32, limit: u32, can_upload: bool }`; `blocked_banners(app, guild) -> Vec<Snowflake>`.

- [ ] **Step 1: Failing tests.**
  - `row_cosmetics_from_member`; `row_cosmetics_none_when_setting_off`.
  - `picker_sections_none_instance_then_communities_with_banners`; `picker_lists_only_communities_user_is_in`; `communities_without_banners_get_no_section`.
  - `fonts_default_first_with_licence_line`.
  - `banners_tab_counts_against_the_limit`.
  - `worn_by_only_for_source_members` (the list of a community the user is not in carries none).
- [ ] **Step 2–4:** FAIL → implement → PASS → gate.
- [ ] **Step 5: Commit** `feat(core): cosmetics selectors`.

### Task 23: `fluxer-core` the "Show member name styles" setting

**Phase:** C · **Depends on:** — · **Crates:** `fluxer-core`

**Files:** Modify `crates/fluxer-core/src/machine/settings.rs` (`[accessibility] show_member_name_styles: bool`, default `true`, Decision 9), `persist.rs` if the table needs a key, README. Test: unit tests in `machine/settings.rs`.

**Produces:** `MachineSettings::accessibility.show_member_name_styles: bool`; `UserAction::SetShowMemberNameStyles(bool)`.

- [ ] **Step 1: Failing tests.** `defaults_to_on`; `round_trips_through_settings_toml`; `old_settings_file_without_key_reads_on`; `io_baseline_is_unchanged` passes with its fixture unchanged: the field is `#[serde(default = "yes", skip_serializing_if = "is_true")]`, so a default file is byte-identical.
- [ ] **Step 2–4:** FAIL → implement → PASS → gate.
- [ ] **Step 5: Commit** `feat(core): show member name styles setting`.

---

## Phase U — client UI and platform

### Task 24: `fluxer-ui` member-list viewport tracking and row-level hover

**Phase:** U · **Depends on:** — · **Crates:** `fluxer-ui`

**Goal:** spec §7's prerequisite: images (avatars today, banners and fonts later) are requested only for rows within the viewport ± one screen. Spec §5.9: a row-level hover target. **No visual change.**

**Files:** Modify `crates/fluxer-ui/src/screens/main/member_list.rs` (`scrollable(...).on_scroll(Message::MemberListScrolled)`, a row `mouse_area` with `Hovered::MemberRow(user_id)`), `crates/fluxer-ui/src/screens/main/media.rs` (`Hovered::MemberRow(Snowflake)`; `wanted` requests only `visible_rows`; the avatar animates when either `Member` or `MemberRow` is hovered), the per-account UI state (`AccountUi`) for the viewport. Test: `crates/fluxer-ui/tests/member_list_viewport.rs`.

**Produces:** `member_list::row_height(member: &MemberModel) -> f32` (two-line and #1413 three-line heights as drawn); `member_list::visible_rows(groups: &[MemberGroupModel], viewport: MemberViewport) -> std::ops::Range<usize>` with `MemberViewport { offset_y: f32, height: f32 }` (a missing viewport means the first screen); `media::State::is_row_hovered(user: Snowflake) -> bool`.

- [ ] **Step 1: Failing tests.**
  - `visible_rows_cover_viewport_plus_one_screen` (with group headers and three-line rows).
  - `wanted_requests_only_rows_near_viewport`: 1,000 members, scrolled to the middle → avatar requests only for that range.
  - `row_hover_animates_the_avatar`; `leaving_the_row_stops_it`.
  - Existing member-list scenes (`light_member_list`, `member_list_custom_status`, `activity_member_*`) unchanged.
- [ ] **Step 2–4:** FAIL → implement → PASS → gate. **No existing golden changes.**
- [ ] **Step 5: Commit** `feat(ui): member list requests images near the viewport; row hover`.

### Task 25: The restricted loader: allow-listed banners and font bytes

**Phase:** U · **Depends on:** — · **Crates:** `fluxer-ui` (the trait), then `fluxer-platform` (the implementation), then `apps/fluxer` (nothing new to inject; one test). One trait method and its only implementation cannot land apart.

**Goal:** Decisions 5 and 6; spec §6.4: "The Flaxative image cache must start enforcing `MediaHttp::allows` for banner and font URLs."

**Files:**
- Modify: `crates/fluxer-ui/src/images.rs` (`RestrictedKind`, `RestrictedBytes`, `ImageLoader::load_restricted` with a default body, `Images::request_restricted(url, kind) -> Task<Message>`), `crates/fluxer-platform/src/images.rs` (`ImageCache` keeps its `MediaHttp`; `load_restricted` checks `allows`, caps the stream at 1,572,864 bytes for banners and 1,048,576 for fonts, uses the disk cache keyed by URL, decodes banners as images and returns fonts as bytes), `CLAUDE.md` (Decision 5's sentence), READMEs
- Test: `crates/fluxer-platform/tests/restricted_loads.rs`, `apps/fluxer/tests/restricted_loads_origins.rs`

**Produces:** `pub enum RestrictedKind { NameplateStill, NameplateAnimated, Font }`; `pub enum RestrictedBytes { Image(LoadedImage), Font(FontBytes) }`; `pub struct FontBytes { pub bytes: Arc<[u8]>, pub hash: [u8; 32] }` (SHA-256 of the content).

- [ ] **Step 1: Failing tests.**
  - `banner_from_another_host_is_refused_without_a_request` (a local server on another port records zero hits).
  - `font_from_another_host_is_refused`; `same_host_other_port_is_refused`.
  - `font_over_1_mib_is_cut_off_while_streaming` (the server records the connection closed before the end).
  - `banner_over_1_5_mib_is_refused`.
  - `font_is_cached_on_disk_by_url`.
  - `ordinary_load_is_unchanged` (Decision 6).
  - `allowed_hosts_are_every_accounts_media_hosts` (`apps/fluxer`, two devserver worlds): a banner of world 2's media host loads while world 1 is in front.
- [ ] **Step 2–4:** FAIL → implement → PASS → gate.
- [ ] **Step 5: Commit** `feat(images): allow-listed loads for banners and fonts`.

### Task 26: `fluxer-ui` the banner layer: fade, scrim, offline, three-line rows, contrast

**Phase:** U · **Depends on:** 18, 22, 24, 25 · **Crates:** `fluxer-ui`

**Files:** Create `crates/fluxer-ui/src/widgets/nameplate.rs`; modify `screens/main/member_list.rs` (the banner under the row content), `screens/main/model.rs` (`MemberModel.cosmetics: Option<RowCosmetics>`), `screens/main/media.rs` (`wanted` adds still banners of visible rows through `request_restricted`). Test: `crates/fluxer-ui/tests/member_list_banners.rs`.

**Produces:** `nameplate::layer(image: Option<&Handle>, row: Size, text_width: f32, theme: &Theme, opacity: f32) -> Element<'_, Message>`; `nameplate::FADE_START = 0.30`, `FADE_END = 0.70`, `SCRIM_ALPHA_DARK = 0.55`, `SCRIM_ALPHA_LIGHT = 0.70`, `SCRIM_PAD = 8.0`; `nameplate::cover_rect(image: Size, row: Size) -> Rectangle` (anchored right, centre crop vertically).

- [ ] **Step 1: Failing tests.**
  - `cover_rect_anchors_right_and_crops_centre` for 248×40, 248×64 and the 2x sizes.
  - `fade_is_transparent_before_30_and_opaque_after_70_percent` (sampled from a render).
  - `scrim_covers_text_width_plus_8`.
  - `contrast_of_text_chat_over_white_and_black_banners_is_at_least_4_5` in Dark and Light, computed over the worst-case blend of banner, fade and scrim.
  - `offline_banner_is_at_0_3`.
  - `banner_shows_in_streamer_mode`.
  - `crown_presence_and_controller_drawn_above_the_banner` (pixel probes).
  - `still_banners_decoded_stay_within_40` (`cosmetics_large`, at one scroll position).
  - Scenes, Dark and `light_`: `member_list_banner`, `member_list_banner_offline`, `member_list_banner_activity` (#1413 three-line row with its green timer on the scrim), `member_list_banner_long_name`.
- [ ] **Step 2–4:** FAIL → implement → PASS → gate. **No existing golden changes**; the plain-row scenes stay as they are.
- [ ] **Step 5: Commit** `feat(ui): member banners behind member list rows`.

### Task 27: `fluxer-ui` banner hover animation

**Phase:** U · **Depends on:** 26 · **Crates:** `fluxer-ui`

**Files:** Modify `screens/main/media.rs` (`wanted` adds the hovered row's animated banner; `Animate` plays it from `hover_since`), `widgets/nameplate.rs`. Test: `crates/fluxer-ui/tests/member_list_banner_hover.rs`.

- [ ] **Step 1: Failing tests.**
  - `hover_requests_the_animated_url_and_plays_from_frame_0`.
  - `hover_leave_returns_to_the_still_frame` (**Review Focus 5**).
  - `gif_auto_play_does_not_animate_banners`.
  - `reduced_motion_keeps_the_still`.
  - `unfocused_window_stops_the_banner_animation` (**Review Focus 5**).
  - `only_one_animation_at_a_time`: moving the pointer to another row drops the first animation from `wanted`.
  - `animation_decoded_at_1x_when_scale_is_1` (the requested `size`).
  - Scene, Dark and `light_`: `member_list_banner_hover` (a fixed frame of the animated banner).
- [ ] **Step 2–4:** FAIL → implement → PASS → gate.
- [ ] **Step 5: Commit** `feat(ui): banners animate while their row is hovered`.

### Task 28: `fluxer-platform` font validation

**Phase:** U · **Depends on:** 25 · **Crates:** `fluxer-platform`

**Files:** Create `crates/fluxer-platform/src/cosmetic_fonts.rs`, `crates/fluxer-platform/tests/cosmetic_fonts_corpus.rs` (the generator, as Task 7's); modify `Cargo.toml` (`ttf-parser = "0.25"`, `cosmic-text = "0.15"`: the versions iced 0.14 resolves; `cargo tree -d` shows no second copy), `src/images.rs` (`load_restricted(.., Font)` runs `validate` on `spawn_blocking`), README. Test: `crates/fluxer-platform/tests/cosmetic_fonts.rs`.

**Produces:** `pub fn validate(bytes: &[u8], expected_family: &str) -> Result<FontMetrics, FontRefusal>` with `FontMetrics { family: String, w_advance_16px: f32, x_height_ratio: f32 }` and `FontRefusal` naming the rule (the reason codes of Task 1); `pub const VALIDATION_BUDGET: Duration = Duration::from_secs(2)`. Runs inside `catch_unwind`; a panic or the budget is a refusal. It shapes a fixed string (`"The quick brown fox 0123456789"`) plus the expected display names through cosmic-text.

- [ ] **Step 1: Failing tests.**
  - `accepts_both_fixture_fonts`.
  - One per rule of Global Constraints, from mutations of the fixtures (as Task 7).
  - `family_must_match_the_payload`.
  - `unusable_when_w_is_narrower_than_6px_or_x_height_under_30_percent` (fixture with scaled `hmtx`/`OS/2`).
  - `malformed_font_corpus_never_panics_or_overruns` (**Review Focus 3**): 2,000 seeded mutants of both fixtures; no panic escapes, each call returns within 2 s, and the whole run finishes within 60 s.
- [ ] **Step 2–4:** FAIL → implement → PASS → gate.
- [ ] **Step 5: Commit** `feat(platform): validate cosmetics fonts before loading`.

### Task 29: `fluxer-ui` the font registry and names in member fonts

**Phase:** U · **Depends on:** 22, 28 · **Crates:** `fluxer-ui`

**Files:** Create `crates/fluxer-ui/src/cosmetic_fonts.rs`; modify `app.rs` (`Local` holds `LoadedFonts`, machine-wide), `screens/main/member_list.rs` (the name's `Font`), `screens/main/media.rs` (fonts of visible rows are requested). Test: `crates/fluxer-ui/tests/member_list_fonts.rs`.

**Produces:** `LoadedFonts { by_hash: HashMap<[u8; 32], LoadedFont>, bytes_total: usize }`; `LoadedFonts::font_for(&self, row: &RowFont) -> Option<iced::Font>` (a `Font::with_name` of the family, only once loaded); `LoadedFonts::want(&self, row: &RowFont) -> bool`; `LoadedFonts::loaded(&mut self, row: &RowFont, bytes: FontBytes, metrics: FontMetrics) -> Option<Task<Message>>` (`iced::font::load`); `MAX_FONTS = 12`, `MAX_FONT_BYTES = 8 * 1024 * 1024`.

- [ ] **Step 1: Failing tests.**
  - `loads_lazily_only_for_visible_rows`.
  - `thirteenth_font_uses_the_default`; `over_8_mib_uses_the_default`.
  - `same_bytes_from_two_instances_load_once`.
  - `bundled_family_is_refused`; `same_family_other_hash_is_refused`.
  - `not_loaded_or_refused_draws_font_sans_medium`.
  - `server_font_never_reaches_messages_or_popouts` (**Review Focus 3**): with ada's font loaded, the message author line, the mention pill, the profile popout and the autocomplete row use the bundled fonts (their `Font` is inspected in the view tree).
  - Scenes, Dark and `light_`: `member_list_name_font` (sans and serif rows), `member_list_name_font_fallback` (the `é` name), `member_list_name_font_refused`.
- [ ] **Step 2–4:** FAIL → implement → PASS → gate.
- [ ] **Step 5: Commit** `feat(ui): member names in their cosmetics font`.

### Task 30: `fluxer-ui` the picker, "Edit community profile" and the Profile card

**Phase:** U · **Depends on:** 21, 22, 26, 29 · **Crates:** `fluxer-ui` (and one row in `crates/fluxer-core/src/menus/guild.rs`, a registration-size edit)

**Files:** Create `screens/main/cosmetics_picker.rs`, `screens/main/modals/community_profile.rs`; modify `crates/fluxer-core/src/menus/guild.rs` ("Edit community profile", shown only when supported, Decision 8; the module doc's "left out" list loses it), `screens/settings/profile.rs` ("Name style" card), `app.rs` routing. Test: `crates/fluxer-ui/tests/cosmetics_picker.rs`.

- [ ] **Step 1: Failing tests.**
  - `guild_menu_has_edit_community_profile_only_when_supported` (the `guild_menu` golden unchanged).
  - `sheet_has_name_banner_and_name_font_sections`.
  - `clicking_a_banner_previews_on_the_live_sample_row_in_both_themes`.
  - `save_remove_and_use_in_all_communities_send_their_actions`.
  - `blocked_save_shows_the_error`: the text names the community block.
  - `unavailable_font_listed_as_unavailable`.
  - `profile_card_use_in_all_my_communities_calls_everywhere`; `profile_card_hidden_when_unsupported` (the `settings_profile*` goldens unchanged).
  - Scenes, Dark and `light_`: `community_profile_sheet`, `cosmetics_picker_banners`, `cosmetics_picker_fonts`, `settings_profile_name_style`.
- [ ] **Step 2–4:** FAIL → implement → PASS → gate.
- [ ] **Step 5: Commit** `feat(ui): banner and font picker, Edit community profile`.

### Task 31: `fluxer-ui` the community Banners tab

**Phase:** U · **Depends on:** 21, 22, 26 · **Crates:** `fluxer-ui`

**Files:** Create `screens/entity_settings/guild/banners.rs`; modify `screens/entity_settings/guild/mod.rs` (the tab), the upload flow reused from `screens/main/soundboard/upload.rs` (system dialog, file read by the shell, `image_data_uri`). Test: `crates/fluxer-ui/tests/guild_settings_banners.rs`.

- [ ] **Step 1: Failing tests.**
  - `tab_visible_with_create_or_manage_expressions_and_capability`.
  - `grid_shows_still_previews_animating_on_hover`.
  - `upload_shows_a_5_to_1_centre_crop_preview` (Q10).
  - `rename_and_delete_follow_permissions`.
  - `count_against_limit_shown` ("3 / 20").
  - Scenes, Dark and `light_`: `guild_settings_banners`, `guild_settings_banner_upload_crop`.
- [ ] **Step 2–4:** FAIL → implement → PASS → gate.
- [ ] **Step 5: Commit** `feat(ui): community Banners tab`.

### Task 32: `fluxer-ui` moderation: block and reset

**Phase:** U · **Depends on:** 21, 22 · **Crates:** `fluxer-ui` (and the member menu rows in `crates/fluxer-core/src/menus/user.rs`, registration-size)

**Files:** Modify `screens/entity_settings/guild/moderation.rs` ("Banners from other communities"), the member context menu (`crates/fluxer-core/src/menus/user.rs`: "Block this banner here", "Reset banner and font"). Test: `crates/fluxer-ui/tests/cosmetics_moderation.rs`.

- [ ] **Step 1: Failing tests.**
  - `blocked_list_editable_with_manage_guild`; `hidden_when_unsupported` (the `guild_settings_moderation` golden unchanged).
  - `block_here_shown_for_a_worn_external_banner_with_manage_guild`.
  - `reset_shown_with_manage_nicknames_when_member_has_cosmetics` (the `member_menu*` goldens unchanged).
  - Scenes, Dark and `light_`: `guild_settings_moderation_blocked_banners`, `member_menu_cosmetics`.
- [ ] **Step 2–4:** FAIL → implement → PASS → gate.
- [ ] **Step 5: Commit** `feat(ui): block and reset member cosmetics`.

### Task 33: `fluxer-ui` the "Show member name styles" toggle (the one golden change)

**Phase:** U · **Depends on:** 23, 26, 29 · **Crates:** `fluxer-ui`

**Files:** Modify `screens/settings/accessibility.rs` (the switch under Visual), `crates/fluxer-ui/tests/form_widgets_settings_rows.txt`, the settings search index if it lists rows, `docs/parity/settings.toml` (entry `accessibility-show-member-name-styles`, status `done`, owner `21` (written `15` at first; #1486), note "Flaxative-only"). Test: `crates/fluxer-ui/tests/settings_accessibility_cosmetics.rs`.

- [ ] **Step 1: Failing tests.**
  - `toggle_off_draws_plain_rows`: `cosmetics` scenario, toggle off, the member list renders the same as without cosmetics.
  - `parity_entry_exists`.
  - **Changed golden:** `settings_accessibility.png`, redrawn in the docker image, the PR showing old and new side by side. `changed_goldens_are_only_settings_accessibility`: `git diff --name-only origin/cosmetics -- fixtures/golden` lists only it and added files.
- [ ] **Step 2–4:** FAIL → implement → PASS → gate.
- [ ] **Step 5: Commit** `feat(ui): Show member name styles`.

---

## Phase A — acceptance

### Task 34: `apps/fluxer` acceptance tests

**Phase:** A · **Depends on:** 27, 30, 31, 32, 33

**Files:** Create `apps/fluxer/tests/member_cosmetics_acceptance.rs`. In-process, against the devserver (`cosmetics`, `cosmetics_unsupported`, `cosmetics_large`), with `MemoryTokenStore` and `Paths::under(tempdir)`; no window, keyring or desktop.

- [ ] **Step 1: Write the tests.**
  - `upstream_server_gets_zero_cosmetics_requests` (Charles's rule): `cosmetics_unsupported`; login, READY, open a community and its member list, open the guild menu, a member menu, Settings → Profile and community settings. The devserver's `RequestLog` has no path under `/cosmetics`, `/nameplates`, `/nameplate-blocklist`, `/members/@me/cosmetics`, `/users/@me/cosmetics` or `/admin/cosmetics`, and no media request under `nameplates/` or `cosmetic-fonts/`.
  - `wear_a_banner_and_font_and_see_it_on_another_account`: account 1 saves; account 2 (the second persona, same guild) receives `GUILD_MEMBER_UPDATE`, and its member-list model has the banner and font.
  - `everywhere_skips_a_blocking_community`.
  - `community_banner_cleared_when_wearer_leaves_source`.
  - `moderator_reset_and_block_clear_the_row`.
  - `nameplates_update_refreshes_the_banners_tab`.
  - `scrolling_1000_members_keeps_banners_within_budget` (**Review Focus 5**): `cosmetics_large`; scroll top to bottom in 20 steps; at every step decoded still banners ≤ 40 and the `Images` budget holds; no animation without hover.
  - `cosmetics_urls_never_leave_the_media_host`: every request the image cache made is on a media host of its account.
- [ ] **Step 2:** run; fix failures in the owning crate as separate commits named after the crate.
- [ ] **Step 3:** gate.
- [ ] **Step 4: Commit** `test: member cosmetics acceptance`.

### Task 35: Docs, parity, Charles's checklist, full review

**Phase:** A · **Depends on:** 15, 34

**Files:**
- Create: `docs/acceptance/member-cosmetics.md`, `docs/parity/member-cosmetics.md` (every new string with its spec section; deviations: Decisions 7, 8, 9; Flaxative-only cosmetics, since the web client shows none)
- Modify: `docs/parity/settings.toml`, `docs/parity/README.md`, `docs/screenshots/README.md` (the new scenes), the program overview (row 21 built), the READMEs of `fluxer-proto`, `fluxer-api`, `fluxer-devserver`, `fluxer-core`, `fluxer-platform`, `fluxer-ui`

- [ ] **`docs/acceptance/member-cosmetics.md`:**
  - what the automated suite covers (Tasks 19, 24–34, the scenes);
  - **Charles's checklist**, after his server deploy: on `fluxer.forked.io`, upload a banner on the admin panel and in a community, wear both, "Use in all my communities", see them on a second account, hover (animated) and leave (still), a font with an accented name, Light theme, offline member, block and reset as moderator, leave the source community and see the banner go, and Settings → Accessibility off;
  - Q1–Q12 with the defaults the build uses;
  - the open `question` and `follow-up` issues.
- [ ] **Follow-up issues** (Decision 14), each labelled `follow-up` in this milestone.
- [ ] **Full review:** one fresh reviewer on the whole `cosmetics` branch against the spec. They check every Review Focus test; run `git diff --name-only origin/settings...origin/cosmetics -- fixtures/golden` and confirm only `settings_accessibility.png` changed; grep `fluxer-ui` for any `iced::font::load` outside `cosmetic_fonts.rs` and any server font used outside `member_list.rs`; confirm no cosmetics `ApiRequest` can be emitted without the capability. Findings become PR comments; anything deferred becomes a `follow-up` issue linked before merge.
- [ ] `cargo xtask parity-check` green; then the gate.
- [ ] **Commit** `docs: member cosmetics`.
