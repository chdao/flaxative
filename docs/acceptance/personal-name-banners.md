# Personal name banners acceptance

A member-list name banner of the user's own (one by default), uploaded, replaced and deleted from
the "Your banner" card of the cosmetics picker ("Edit community profile" and Settings → Profile →
"Name style"), worn in one community or in all of them, and a community switch that decides
whether members' own banners are shown there (spec
`docs/superpowers/specs/2026-11-28-fluxer-native-personal-name-banners-design.md`, plans
`docs/superpowers/plans/2026-11-28-personal-name-banners-{server,client}.md`, tracking issue
#1516; Charles, 2026-11-28: "each user can upload its own name style banner? kind of like the
profile banner?", "One per user is right.", "Yes, communities should have a setting to decide if
they display personal banners." and "Go"). This file lists what the automated suite covers, the
checklist only Charles can run on `fluxer.forked.io` once the server half is deployed, his
answers D1–D3, and the open issues. Written by personal name banners client Task 10. The feature
list, the deviations and the new strings are in `docs/parity/member-cosmetics.md` ("Personal name
banners").

**Result: not accepted yet.** Both halves are built and tested without the live instance.

- **Server:** fork branch `feat-personal-nameplates` of `charles/fluxer` (PR 29), under review,
  **not merged and not deployed**. Merging and deploying
  (`.forgejo/DEPLOY-personal-name-banners.md`) are Charles's.
- **Client:** integration branch `feat-personal-nameplates` (client Tasks 1–10). It merges into
  `settings` only on Charles's go.

## What the automated suite covers

Everything runs against `fluxer-devserver` and checked-in fixtures; no test contacts
`fluxer.forked.io`. Pictures are made-up art from `fluxer_devserver::images`.

- **The wire** (`fluxer-proto`, Task 1): the shared fixtures are the fork's
  `packages/constants/fixtures/personal_nameplates/`, vendored byte for byte under
  `fixtures/cosmetics/personal/` with their SHA-256 in `SOURCE` (`fixtures_match_source`; Task 10
  compared each with `cmp` against the fork's branch head `06e53d4b0`). `personal` reads `true`
  only from `true`; `nameplate_flags` keeps every bit (`0b10110` → `0b10111` and back,
  `nameplate_flags_unknown_bits_survive_the_round_trip`), garbage reads as 0; `Debug` of every new
  type names no id, hash, URL or `data:` (`debug_prints_no_id_hash_or_url`).
- **The vendored OpenAPI** (Task 10) was the head of the fork's `feat-personal-nameplates`;
  since #1520 it and the shared fixtures are from the fork's `main`, after the merge
  (`crates/fluxer-proto/spec/SOURCE`).
  `spec_contract_personal_nameplates` checks the slot routes (and that no personal route names an
  id), `PersonalNameplate`, `PersonalNameplates` and its `limits`, `MyGuildCosmetics`, the upload
  body, the personal fields of the save, "everywhere" and reset bodies, `nameplate.personal`
  (`const: true`), `nameplate_flags` on `GuildResponse` and `GuildUpdateRequest`,
  `MAX_PERSONAL_NAMEPLATES` and `features.personal_nameplates`; `nameplate_flags` and
  `hidden_count` left the `not_in_spec` lists.
- **The calls** (`fluxer-api`, Task 2): every route by slot, never by id; `MAX_PERSONAL_NAMEPLATES`;
  the 503 with `Retry-After`; garbage answers are errors, never panics.
- **The capability** (Task 3): `Session::personal_nameplates` is the last live READY's answer
  (never discovery alone, never a cached READY); what sends is `personal_nameplates_live()`, that
  answer on the connection that gave it. `no_personal_request_without_capability`,
  `no_personal_field_before_this_connections_ready`, `personal_draft_dropped_when_a_ready_drops_the_feature`,
  `needs_personal_is_exhaustive`.
- **The store and the card's model** (Task 4): loads once, refreshed after each write; the
  error mapping; `card_model_for_each_state` (empty, worn here, hidden here, limit 0 with and
  without a banner, offline, busy), `preview_follows_the_server_rule`,
  `replace_forgets_the_old_urls`, `community_banner_change_forgets_nothing`,
  `personal_logs_name_no_banner`.
- **The devserver** (Task 5; `crates/fluxer-devserver/tests/personal_nameplates.rs`):
  `cosmetics_personal` (Quiet Room hides them, ada's animated banner and its replace, grace at
  limit 0), the routes as the fork serves them, the resolve rule, the PATCH refusing bit 1 and
  keeping stored bits; the other cosmetics scenarios byte for byte unchanged. Task 10 added
  `cosmetics_personal_accounts` (a second login, and the same scenario again on `localhost`) and
  the request log's JSON bodies of the cosmetics routes and a guild's PATCH
  (`request_log_keeps_small_json_bodies`; a login's body is never kept).
- **Forgetting** (Task 6): `forget_removes_memory_and_disk_files`, a forget racing a load, and
  the runtime's `ForgetMedia` reaching both caches.
- **The UI** (Tasks 7–9): the shared upload flow; the card (exact count text, buttons off while
  offline, the confirms, the hidden explanation as text right after the switch, the animated
  preview on hover only, the accessible names); the Moderation switch (state from bit 0, the
  PATCH with bit 0 only); the member menu's wording; a personal row laid out exactly as a
  community row. Scenes in `PERSONAL_BANNER_SCREENS` (Dark and Light). **No existing golden
  changed**: every other scene runs without the capability. The whole screenshot suite was run
  again on lavapipe in the `fluxer-native-shots:u2204` image after the review fixes, at
  `b770ff87f` (the last commit to touch code): 576 scenes, every one matching its golden (log
  `~/src/fluxer-native-target/pnp-shots-review.log`); the `docs/screenshots` copies of the
  personal scenes equal their goldens.
- **End to end** (`apps/flaxative/tests/personal_banners_acceptance.rs`, Task 10): the whole client
  in-process, a `MemoryTokenStore`, `Paths::under(tempdir)`, the window's part played as
  `flaxative_ui::app` plays it (the sheet's and the Profile tab's `sync`/`update`, the card's
  messages, `Images::sync_forgotten`, the window's `ImageCache`, also the runtime's). No window,
  keyring or desktop.
  - `upstream_and_old_fork_get_zero_personal_requests` (Charles's capability rule): an account
    on the fork before this release (`cosmetics`) and one on upstream, in one client. Both
    picker hosts, community settings → Moderation with the switch's edit and "Save changes", the
    member menu, Save, "Use in all communities", and every personal action sent as a stale view
    would: neither world gets a `/users/@me/nameplates` request, a `GET …/members/@me/cosmetics`
    or a body with `personal_nameplate_id`, `personal_nameplate` or `nameplate_flags`; no card
    shows; the old fork's rows and menus are today's (its saves still go, without the personal
    field).
  - `upload_wear_and_see_it_from_a_second_account`: "Upload banner…", the picked file, "Upload";
    "0 / 1" then "1 / 1"; "Wear it here" and Save send `personal_nameplate_id`; the second login
    gets the member update and draws the picture from the world's media host.
  - `hiding_community_shows_the_fallback_to_others_and_explains_it_to_the_wearer`: in "Quiet
    Room" ada shows "Dunes"; the user's card says "Quiet Room doesn't show members' own banners.
    Members here see the banner below instead."; their choice is kept but not shown. Then
    "Show members' own banners" off in "Forked": the PATCH is `{"nameplate_flags": 1}`, the store
    holds `0b101` (the unknown bit kept by the server), the second login sees ada's fallback
    "Aurora"; on again (`0`): her banner is back, nothing chosen again.
  - `replaced_banner_reloads_from_the_new_url` (Review Focus 3): ada's replace → the row's URL
    changes, the old picture leaves memory and disk, the next frame loads the new one from the
    server.
  - `delete_takes_it_off_everywhere`: from Settings → Profile, "Use in all my communities" (the
    result line counts "Quiet Room": "1 doesn't show members' own banners; your banner below
    shows there."), then "Delete" with its confirm: off in every community for both logins, the
    card empty, the picture forgotten; an upload at once is told "Your old banner is still being
    removed. Try again in a moment." (503 with `Retry-After`).
  - `reconnect_holds_personal_writes_until_ready`: the gateway drops and its READY is held: the
    card stays with its buttons off; Save with a "Wear it here" draft sends the community choice
    only and no personal request leaves; after the READY, Save sends it.
  - `resume_keeps_the_card_and_the_flags`: after a RESUMED the card is kept without a reload and
    the flags keep every bit; the switch sends bit 0 only; a fresh READY brings the same flags and
    banner back.
  - `two_accounts_on_two_servers_stay_apart`: the same user on two servers with the same ids:
    one's upload and save never reach the other, each card counts its own server's banner, and a
    replace on one server forgets only that server's picture.
  - Across all: the client's log, at `trace` for its own crates, names no banner id and no hash.

### What the automated run cannot show

The deployed server (its jobs, the per-minute cron, the media proxy's caches and the edge), real
pictures and two real accounts on `fluxer.forked.io`, KDE and Windows by hand, and the admin
panel.

## Charles's checklist

After the server deploy (`.forgejo/DEPLOY-personal-name-banners.md`), with Flaxative from
`feat-personal-nameplates` (or `settings` once merged), and a second account in another client or
on another machine:

1. **Upload, wear, see it.** In a community: "Edit community profile" → "Your banner" →
   "Upload banner…", a still picture first: the preview is cut to 5:1 from the middle, "Upload",
   the card says "1 / 1". Turn "Wear it here" on and Save. On the second account the member list
   row shows it within a few seconds. Replace it with an animated GIF or WebP: hovering the row
   (and the card's picture) animates it; nothing animates without hover.
2. **"Use in all my communities"** (Settings → Profile → "Name style"): the result line says how
   many communities it was applied in, and how many of them don't show members' own banners.
3. **The community switch.** In a community you own, Community settings → Moderation →
   "Name banners": turn "Show members' own banners" off and "Save changes". The second account
   sees your community or instance banner choice there instead (the fallback), and your card
   there explains it. Turn it on again: your banner comes back, with nothing to choose again.
4. **Block.** From the second account (with `MANAGE_GUILD` in a community where you wear it):
   "Block this member's banner here", confirmed. Your row there loses it; your card there says
   "This community blocks your banner." Replace your picture: it stays blocked there.
5. **Replace and delete.** Replace the picture, then "Delete" (confirm: "Delete your banner? It
   comes off in every community where you wear it."): each time the second account's row follows
   within seconds. Uploading again right after a delete may say "Your old banner is still being
   removed. Try again in a moment." for a few seconds.
6. **Light theme** (Settings → Appearance): the card, the switch and the rows.
7. **The admin panel:** the limits page has the `max_personal_nameplates` row (1 by default); a
   user's page lists their "Personal name banners", and "Clear field → Personal name banner"
   deletes them (every wearer stops showing it); the trait `no_personal_nameplates` stops that
   user from uploading, replacing or wearing one (`MISSING_PERMISSIONS`). Setting the key to 0 in
   every rule that names it turns the feature off for everyone; the card then says "Your
   instance doesn't allow personal banners on your account right now. It isn't shown anywhere."
   to a user who still has one, with "Delete" only.
8. **An instance without it:** an account on upstream or on a fork build without this release
   shows no card, no switch and the old menu wording, and sends nothing personal (checked
   automatically; a glance is enough).

## D1–D3, as Charles answered them (spec §11, 2026-11-28, "Go")

1. **D1:** communities show members' own banners by default (`HIDE_PERSONAL_NAMEPLATES`, bit 0
   of `nameplate_flags`, is clear); a community's admin turns them off.
2. **D2:** where a community hides them, the member's row shows their community or instance
   banner choice there (the two slots: `nameplate_id` is the fallback, `personal_nameplate_id`
   the personal choice).
3. **D3:** the planned "banners from other communities" switch (#1494) will hide reversibly too,
   as bit 1 of the same field. It is not built here (it needs its own server index); the server
   refuses bit 1 until then and Flaxative keeps every bit it reads. Noted on #1494.

## Open issues

- #1494: "Allow banners from other communities", as bit 1 (D3; comment of 2026-11-28).
- #1518: pan and zoom in the upload's crop (spec §8.1 cuts from the middle).
- #1519 (ask Charles): a "Report this banner" item (spec §6.3).
- #1520: re-vendor the OpenAPI document and the shared fixtures once fork PR 29 merges (done).
