# Game icons acceptance

A Steam game's square picture on the member list's Activity cards (48 px at the card's right
end, as tall as its three tight lines, since 2026-11-29, spec §7.8; 64 px earlier that day;
before that 40 px at the right end of the row's game block,
and 16 px before the name until #1523) and in the "Playing" card of the profile popout and modal
(64 px; 32 px until #1523): the picture the server cut from the game's Steam cover, else its
icon enlarged, else a controller glyph, on a server that advertises `game_icons` (spec
`docs/superpowers/specs/2026-11-28-fluxer-native-game-icons-design.md`, plans
`docs/superpowers/plans/2026-11-28-game-icons-{server,client}.md`, tracking issue #1502;
Charles's request of 2026-11-28: "Game icons should be shown in the activity bar."). This file
lists what the automated suite covers, the checklist only Charles can run on
`fluxer.forked.io` once the server half is deployed, his answers D1–D3, and the open issues.
Written by game icons client Task 9. The feature list, the deviations and the new string are
in `docs/parity/activity.md` ("Game icons").

**Result: not accepted yet.** Both halves are built and tested without the live instance.

- **Server:** merged into `main` of `charles/fluxer` (fork PR 28, `b9d1907e4`), **not
  deployed**. Deploying is Charles's (spec §10 step 4).
- **Client:** integration branch `feat-game-icons` (client Tasks 1–9). It merges into
  `settings` only on Charles's go.

## What the automated suite covers

Everything runs against `fluxer-devserver` and checked-in fixtures; no test contacts Steam or
`fluxer.forked.io`. The devserver never imitates Steam: a fixed table of made-up app ids
(1000001 to 1000008) wears made-up icons, `fixtures/game-icons/*.webp`
(`crates/fluxer-devserver/src/game_icons.rs`).

- **The wire** (`fluxer-proto`, Task 1): `steam_app_id` written only when set and never read
  from a server; `icon` read leniently (a string, an array, `{}`, a hash of 15 or 17
  characters, uppercase, a path, a URL, a number, an unknown source: no icon, never an error);
  `Debug` of an activity, an icon, a hash and the lookup's answer names neither the id nor the
  hash (`debug_prints_neither_id_nor_hash`), and since Task 9 a gateway frame's `Debug` prints
  `d: <redacted>` for op 3, Identify and Resume, so `Effect::SendGateway` never prints the
  game, its id or a token (`envelope_debug_redacts_presence_identify_and_resume`,
  `effect_debug_names_neither_app_id_nor_game`).
- **The capability** (Task 2): `Session::game_icons` from discovery, replaced by every READY,
  false after a logout; while false no id is sent, no lookup made and no slot drawn
  (`no_game_icon_request_without_capability`, the proptest `steam_app_id_frame_matrix` over
  sharing, detection, hiding, invisible and streaming privacy).
- **The own lookup** (Task 3): once per app id, one retry 10 s after a `null` or a failure,
  nothing more (`own_lookup_once_plus_one_retry`); the id goes in the body, never the URL.
- **The restricted load** (Task 5): media hosts only, 128 KiB (64 KiB before #1523) cut off while streaming, WebP
  only, square and at most 128 px (64 before #1523's covers) from the header before any
  pixel, first frame only; a
  refusal is final for the run. Since Task 9 a failed fetch's error (logged, and the UI's
  `ImageError`) no longer carries the URL, whose path holds the icon's hash.
- **The tiles** (Tasks 6–8; the larger tiles of #1523; the Activity section of §7.8,
  Charles 2026-11-29): the Activity section above the groups, absent without players, its
  header's count, the cards' order (latest start first, no start last, by name; each member
  once), three cards until "Show all (N)" and back with "Show less", a card opening the
  profile and the user menu as the row does and highlighted on hover, the card's three tight
  lines (16 + 18 + 14 px) holding their glyphs (accents over capitals drawn above them, no
  ink outside the card), the 48 px picture at the card's right end as tall as the lines and
  level with them, the card 60 px tall (the lines and 6 px above and below) with the
  picture 12 px from its right end, the rows' one muted game line (no clock, no picture), the rows without
  a game unchanged, the list's height and the rows and cards near the viewport as drawn with
  0, 1, 3 and 4 players (collapsed and expanded), the pictures asked for only for the cards
  near the viewport and once per URL (500 players); the cover preferred, the glyph while it
  loads, the icon once it failed or was refused, the icon enlarged on an older server; the
  glyph for an added game, a Steam game without an icon, a load in flight, a refusal and a
  server without game icons; the profile card's 64 px tile; the settings' help sentence
  (`tests/member_list_activity.rs`). Scenes in `ACTIVITY_SECTION_SCREENS`,
  `GAME_ICON_SCREENS` and `GAME_COVER_SCREENS` (redrawn for §7.8).
- **The section by game** (spec §7.10, #1536, Charles 2026-12-02): the members playing
  one game share one card (the same stored icon, else the exact name), the game's name and
  picture once and an 18 px row per player with their own clock right-aligned in
  monospace, the longest playing first; a game of one player keeps the card of §7.8 (its
  goldens unchanged); past six players "+N more" and "Show less" per game; each row opens
  its member's profile and menu; a player leaving shrinks the card, one left is the card of
  §7.8; 400 players in one game stay six rows, and expanded only the rows near the viewport
  ask for avatars (`flaxative-core/tests/games_groups.rs`,
  `tests/member_list_activity_groups.rs`). Scenes `activity_section_grouped` (and Light),
  `activity_section_nine`, `activity_section_nine_expanded`; devserver `activity_groups`.
- **The voice rows' tile** (spec §7.9, Charles 2026-11-29): a playing participant's row is
  as tall as the others and has no text of the game; at its end, left of the state icons, an
  18 × 18 circle, vertically centred; the icon first, else the cover, else the bare glyph
  (also on a server without game icons); the game's name as its tooltip; the pictures asked
  for only for the rows near the sidebar's viewport (their sensors) and once per URL, shared
  with the member list; the tile left out first when the name would keep under 40 px (all
  four state icons below a ~244 px sidebar); hidden with the activity
  (`tests/voice_row_game.rs`, `tests/activity_lines.rs`). Scenes `activity_voice_rows`
  (redrawn, the glyph) and `activity_voice_rows_icon` (`VOICE_ROW_GAME_SCREENS`).
- **End to end** (`apps/flaxative/tests/game_icons_acceptance.rs`, Task 9): the whole client
  in-process with the fake game detector, a `MemoryTokenStore`, `Paths::under(tempdir)` and
  the window's image path played as the shell plays it (`media::game_icons_wanted`,
  `Images::request_restricted`, the window's `ImageCache`). No window, keyring or desktop.
  - `upstream_server_gets_zero_game_icon_requests` (Charles's capability rule): two accounts
    in one client, one on `game_icons` and one on `game_icons_upstream` (the same members and
    presences, icons included, from a server without the capability). Over two minutes of a
    Steam game, a game change, the member lists and popouts, switching accounts and logging
    the first out: the upstream world gets no `steam_app_id`, no lookup and no media request
    under `game-icons/`, and its account draws no slot; the first does all of it, and stops
    looking up after its logout.
  - `steam_game_sends_its_id_and_shows_the_looked_up_icon`: the id goes out, one lookup, the
    own row and card show the icon (the cover, at `size=128` for both),
    ada's cover and grace's icon arrive through presence and are drawn, linus's cover fails
    (500) and his icon is drawn instead, hedy's added game is the glyph, ada keeps hers through
    the scenario's scripted update three seconds in, and a watcher of the user gets the icon,
    never the id.
  - `own_icon_appears_after_the_race`: the first play of a game the instance has not stored:
    `null` and the glyph, the retry 10 s later answers the icon, the row and card show it, no
    third lookup.
  - `added_game_sends_no_id_and_shows_the_glyph`: then a Steam game and "Don't show" for it:
    the next op 3 clears the activity, no further lookup.
  - `fault_icons_fall_back_to_the_glyph`: an icon over 128 KiB, a 48×32 one and a PNG labelled
    WebP are each fetched once and never again while the window keeps drawing, and so is an
    icon whose file redirects off the media host (not followed, its target gets no request,
    refused for the run: #1510); the race's 404 is retried and then drawn. Each faulty row
    draws the glyph.
  - `reconnects_keep_the_app_id` (whole-branch review): a first play while the connection is
    down reaches the server with the id once it is back (IDENTIFY carries the game without
    the id, the READY that grants game icons is followed by an op 3 with it) and the own
    lookup answers; after a resume the frame goes again with the id; after a fresh session
    IDENTIFY without it, then the op 3 with it; viewers keep the icon.
    `reconnects_send_no_app_id_without_the_capability`: nothing ever carries it there.
  - `hostile_icons_read_as_none`: a path where the hash goes and an unknown source draw the
    glyph without a request; extra members around a hash without a file ask the media host
    for that hash only (404), retried by the ordinary rule, never per frame.
  - Across all: the client's log, at `trace` for its own crates, names no app id and no hash.
- **The devserver scenarios** (`crates/fluxer-devserver/tests/game_icons.rs`): `game_icons`
  (ada Q, grace R, hedy's added game, the race through the own lookup; the scripted update at
  3 s keeps ada's icon: `scripted_update_keeps_ada_icon`), `game_icons_faults`,
  `game_icons_hostile`, `game_icons_upstream`, `game_icons_accounts` (the two worlds).
- **The vendored OpenAPI** is the fork's `main` (`crates/fluxer-proto/spec/SOURCE`), and
  `spec_contract_game_icons` checks the lookup's route, request and answer, `GameIconRef`
  against `IconHash` and `GameIcon::from_json`, and `features.game_icons`.

### What the automated run cannot show

The real Steam fetch (server-side, tested in the fork), the deployed instance, a real game on
Charles's machine, KDE and Windows by hand, and two real accounts: the devserver does not
relay one persona's presence to another's sessions (#1512), so "account 1 plays, account 2
sees the icon" is checked in two halves (the watcher gets the icon the server put on the
activity; an account draws the icons in other members' presences).

## Charles's checklist

After the server deploy (spec §10 step 4), with Flaxative from `feat-game-icons` (or
`settings` once merged):

1. Play a Steam game with "Show what I'm playing to others" on. On a second account, within a
   few seconds, the member list's Activity section (above the groups) has a card for you with
   the game's picture at its right end (the cover when the server stored one, else the icon
   enlarged) and the running time, your row has one muted line "controller + game" (no
   time, no picture), and the profile popout's
   "Playing" card shows it at 64 px. Your own row and card show it too (the
   first play of a game the instance never stored may take about 10 s).
2. Run a game added by hand ("Add a game"): the glyph, in both places, on both accounts.
3. "Don't show <game>" from the own line's menu: the activity goes from the second account's
   view, with its icon; nothing is shown again for that game.
4. The same in the Light theme (Settings → Appearance).
4a. With four or more members playing: three cards and "Show all (N)"; pressing it shows
   every card and "Show less". A click on a card opens that member's profile at the card, a
   right click their menu, as their row does. (The section's calls are the orchestrator's,
   listed in spec §7.8: change any of them.)
4c. (#1536) With two or more members playing the same game: one card for the game, its
   name and picture once, then a row per player with their own time on the right, the
   longest playing first; with seven or more, six rows and "+N more", which lists them all
   and becomes "Show less". A click on a row opens that member's profile, a right click
   their menu. When all but one stop, the card goes back to the one-player card. Try it
   offline first with `cargo run -p flaxative -- --devserver activity_groups`.
4b. Join a voice channel while playing (or watch a member who plays): their row in the
   channel sidebar keeps its height, shows no game name, and ends with the game's icon as a
   small circle left of the mute/deafen icons; hovering it names the game. Make the sidebar
   narrow: the name is cut first; with camera, mute, deafen and LIVE all shown, the icon goes
   before anything else.
5. Set the instance limit `feature_game_icons` to 0 for everyone and reconnect: the Activity
   cards draw the controller glyph tile instead of a picture, the help sentence in Privacy & safety → Game
   activity is the old one, and the server logs no Steam request.

## D1–D3, as Charles answered them (spec §11)

1. **D1, what leaves the machine:** "yes": for a Steam game, Flaxative also sends its Steam
   app id, only on a server with the capability, only while the game is shown. The help of
   "Show what I'm playing to others" says so.
2. **D2, the card's size:** "take whatever fits well": 32 px, Steam's own size, never
   upscaled. (Superseded 2026-11-28 by #1523: 64 px, from the cover picture when there is
   one.)
3. **D3, icons in DM, friends and voice rows:** "not sure about this, lets get back to that
   later". Not in v1: those places keep the controller glyph. To raise with him after v1
   ships: #1503.
   For the sidebar voice rows he answered on 2026-11-29: "in a voice channel, instead of
   having the name of the game show, we should only show the icon like on discord"
   (spec §7.9).

## Open issues

- #1503 (ask Charles): icons in the DM list, friends list, call tiles and the own user-area
  line (the voice rows are done, spec §7.9).
- #1504 (ask Charles): icons for non-Steam games, uploaded by the client.
- #1505: a `fluxer_admin` page for the icon table.
- #1506: republish running presences when a slow first fetch finishes.
- #1507: `game_icons_upstream` (serve stored icons, fetch nothing new).
- #1508: icons in the web client (with #1150).
- #1509: icons for other launchers (with #1144).
- #1510: fixed since: an off-host redirect of a banner or font load is refused for the run too.
- #1511: screenshot scenes built before the renderer measure text in fallback fonts.
- #1512: fixed since: the devserver relays one persona's presence to the other personas' sessions of a shared guild (on one world; the two accounts of `game_icons_accounts` are on two worlds).
