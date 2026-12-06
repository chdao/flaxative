# Community tags — design (client half)

Date: 2026-11-30 (contract followed as of 2026-12-01). Tracking issue #1530. It builds on member
cosmetics (spec `2026-11-25-fluxer-native-member-cosmetics-design.md`) and flag banners (spec
`2026-11-29-fluxer-native-flag-banners-design.md`, whose capability rule it reuses). The server
half is the fork's branch `feat-guild-tags`, vendored at `fbd71de2e` (not merged when vendored).

Decisions are marked as in the flag banners spec: **[Charles]** binding, **[default]** proposed to
Charles and built as proposed since he did not answer, **[our call]** chosen here; Charles may
overrule the last two.

## 0. Decided

Charles, 2026-11-29: "We also need to start working on tags like on Discord" (his screenshots: a
short tag with a small badge after members' names, "DOWN", "MOGL", "CUBE"); 2026-11-30: "Lets do
the community tags". **[Charles]**

A community may set a **tag**: one to four letters or digits and a small badge. A member may
**wear** one community's tag; it shows after their name wherever their name is shown with their
identity, in every community and in DMs. One worn tag per user, their choice. **[Charles]**

## 1. The wire (the fork's contract)

The contract is the fork's `packages/constants/fixtures/guild_tags/README.md`, vendored byte for
byte with its fixtures under `fixtures/guild_tags/` (`SOURCE` lists the commit and every file's
SHA-256; `crates/fluxer-proto/tests/guild_tags.rs` `fixtures_match_source` checks them). The REST
routes are in the vendored OpenAPI document (`crates/fluxer-proto/spec/`, `SOURCE`). In short:

- **Community tag** on the guild object: `tag: {text, badge, invite_code?} | null`; `badge` is
  `{emoji_id?, emoji_name?, animated?} | null`: a Unicode emoji, or one of the community's own
  custom emoji, or none **[default: an emoji]**; `invite_code` one of its non-expiring invites
  **[default: offered]**. Set with `PUT /guilds/{g}/tag`, removed with `DELETE` (`MANAGE_GUILD`).
- **Worn tag** on user objects: `tag: {guild_id, text, badge}`, the community's CURRENT tag.
  Where it rides and what its absence means:
  - every whole user others receive (members, message authors and mentions, DM recipients,
    relationships, profiles, a presence's user that has `username`): no key means none;
  - a presence's user with only `id` says nothing about the tag;
  - the user's own object (`GET /users/@me`, READY's `user`, `USER_UPDATE`): an object or `null`
    (none); READY and `USER_UPDATE` say `null` while the profile is hidden or restricted, and
    leave the key out when the server could not read tags;
  - `PATCH /users/@me` never carries it.
  A user whose community is unavailable, or whose profile is hidden or restricted, carries no tag
  on what others receive.
- **Wearing:** `PUT /users/@me/guild-tag {guild_id | null}` answers `{tag}`; `GET
  /users/@me/guild-tag` answers the user's choice (also while the profile is hidden).
- **Tag card:** `GET /guild-tags/{g}` (any logged-in user): `{guild_id, name, icon, tag,
  invite_code?}`; 404 `UNKNOWN_GUILD` when there is no such community, no tag, or the community is
  unavailable.
- **`GUILD_TAG_UPDATE`** `{guild_id, tag | null}` to the community's members after an edit or a
  removal.
- **Community switch:** `nameplate_flags` bit 3 (8) hides OTHER communities' tags inside the
  community (its own is always shown), sent with `nameplate_flags_mask`.
- **Capability:** discovery `features.guild_tags` (only reported) and READY `gateway_features`
  `guild_tags`.
- **The text rule** (`text_validation.json`): at most 64 UTF-16 units; NFKC; no control,
  format, private-use, unassigned or default-ignorable code point; 1 to 4 graphemes; no enclosing
  mark and no combining overlay anywhere; each grapheme a letter or number followed by letters,
  numbers or `Mn`/`Mc` marks, at most 5 code points and 3 marks. The server's answer is final.

## 2. Client rules

- **Capability.** `Session::guild_tags` is the last **live** READY's answer (the flag banners
  rule): never from discovery or a cached READY, kept across a disconnect, false after logout.
  Sending is gated on `guild_tags_live()`. Without it nothing of this shows, a payload's `tag` is
  stored but never drawn, and no tag request or bit 3 leaves (`effect::gate_tags`, which also
  strips bit 3 from a guild PATCH). **[our call]**
- **Merging a worn tag** (`fluxer_core::users`): the newest copy wins, as for avatars, with the
  contract's reading of absence (section 1). READY's own `user` without the key keeps the own tag
  held before it, whatever READY's other copies of the user say. **[our call]**
- **A held community is authoritative.** The chip of a tag whose community the client holds is
  drawn from that guild's own `tag` (a user copy may predate an edit); the guild saying `null`
  draws nothing. Only for a community not held is the user's copy drawn. `GUILD_TAG_UPDATE`
  updates every held wearer, and its `null` takes the tag off them (a removed and re-set tag is
  not worn again by its old wearers until they choose it).
- **The chip's text is bounded** (`guild_tags::bounded_text`): control, format and whitespace
  characters dropped, at most 4 clusters of a character and up to 2 marks. The widget caps the
  drawn width at four wide letters. A badge that is not a plausible emoji is no badge.
- **Hide bit and switch.** In a community with bit 3, a tag of another community is not drawn
  (in that community's member list, messages and voice rows, and in a profile seen from it).
  Accessibility → "Show community tags" (this machine, on by default) hides every chip.
- **The text rule in the client** (`fluxer_proto::models::check_tag_text`) is the server's, in
  its order and with its reasons, as far as the client can tell without Unicode's tables: it
  counts a grapheme as NFKC would compose a Latin, Greek or Cyrillic letter with its first
  distinct accents, segments by combining marks and joins conjuncts as Unicode 15.1's GB9c does
  (a consonant after a Devanagari, Bengali, Gujarati, Oriya, Telugu or Malayalam virama, and the
  later scripts' linkers, as the server's ICU 78 has them: `क्षत्रिय` is three characters), and
  leaves `Cn` to the server. It agrees with
  every row of the fork's table; it is a hint (the Save button), and the server decides.
  **[our call]**: Unicode's normalisation and segmentation tables would be new dependencies.

## 3. Look

- **The chip** (`widgets::tag_chip`): a pill after the name, 4 px from it; 16 px tall in dense
  rows (member list, voice rows, DM and friends rows, compact messages, the user panel), 18 px in
  cozy message headers, profiles, the tag card and previews; radius half the height; padding 5 or
  6 px; the badge 12 or 14 px, 4 px before the text (a Twemoji SVG, or a custom emoji's still
  picture); the text in the UI font's semibold at 11 or 12 px. Colours from the theme: the
  surface under it with 12 % of `text-primary` mixed in, opaque (readable over name banners and
  flags), the text `text-primary`. An offline member's chip is at the row's 30 %.
- **Room.** A chip never changes a row's height. When the name and the chip do not both fit, the
  name is cut first (with an ellipsis) down to 32 px, and below that the chip is dropped. The
  rule holds in every place (`tag_chip::name_line`, or `name_line_within` where more follows on
  the row): what follows keeps its room (a friend's username, a voice row's "(N)", a profile's
  BOT tag), and in a compact message row the name and chip take at most half the first line,
  the message text the rest **[our call]**. A name without a chip is drawn as before.
- **Click and tooltip.** The pointer over a chip names the community (or the text when the user
  is not in it); a click opens the tag card beside it, taking the press from the row.
- **Tag card** (`screens::main::tag_card`): the community's icon, name and chip, then "Go to
  community" when the user is in it, else "Join" (the invite accept modal) when it has an
  invite, else nothing; "Loading…", "This community no longer has a tag." (404) and "Couldn't
  load this tag. Try again in a moment." A card is fetched once per session and dropped at READY,
  at its community's `GUILD_TAG_UPDATE` or `GUILD_UPDATE`.

## 4. Settings

- **Community settings → Tag** (`MANAGE_GUILD`, only with the capability): the text field with
  its count ("3/4") and the rule's line under it, the badge picker (no badge, this community's
  emoji, then Unicode emoji, with a search), the invite selector (the community's invites that
  never expire; hidden with a hint when there are none), the preview chip, "Save" and "Remove
  tag". Refusals are named (a badge emoji no longer the community's, a badge that is not a single
  emoji, a rate limit's wait).
- **Community settings → Moderation:** "Show other communities' tags" (bit 3, inverted).
- **Settings → My Profile → "Community tag":** "None" and each community of the user's that has
  a tag, in rail order (its icon, name and chip); the chosen one checked; a click wears it at
  once. The choice shown is `GET /users/@me/guild-tag`'s answer, asked each time the tab opens on
  a live connection, else the wear answer, else the own user's tag: READY and `USER_UPDATE` say
  `null` while the profile is hidden, which must not uncheck the choice. Off while not live
  ("You can change this once you're connected again.") or while a wear is on its way.
- **Settings → Accessibility → "Show community tags"** (this machine), shown only with the
  capability, as every other piece of tag UI.
- With the capability, the settings search finds "Show community tags". It does not list My Profile's "Community
  tag" (the section exists only with the capability, which the search's rows do not see).

## 5. Tests and pictures

- `crates/fluxer-proto/tests/guild_tags.rs`: the fixtures and their hashes, every shape, the
  text rule on the table, the reading of absent, `null` and malformed tags.
- `crates/fluxer-core/tests/guild_tags.rs`: the capability, the gates, the merge rule (whole
  users, presences, the own user), `GUILD_TAG_UPDATE`, the hide bit, the switch, the bounds, the
  card's states, wearing and its refusals, the selector's `GET /users/@me/guild-tag`, a
  community's save and removal, the Moderation switch.
- `crates/fluxer-ui/tests/guild_tags.rs` (layout, since a chip is below the goldens' 0.5 %
  tolerance): the chip after its name on the name's line in every place, its two heights, the
  cut-then-drop rule, the member list's rows unchanged, hostile texts bounded, badge kinds, the
  card's states and buttons, the Tag tab's refusals, the Profile selector, a narrow compact row
  and friends row, a paragraph break in a tagged name and the card's name, the Accessibility
  switch and its search row only with the capability (so `settings_accessibility` is unchanged).
- Goldens (`crates/fluxer-ui/tests/screenshots.rs`, `GUILD_TAG_SCREENS` of
  `screenshot_suite.rs`): `guild_tags_channel` (Dark and Light), `guild_tags_compact`,
  `guild_tags_hidden`, `guild_tags_card`, `guild_settings_tag`, `settings_profile_community_tag`.
- The devserver's `guild_tags` scenario serves the routes and the events.

## 6. Not in scope

Tags in the web app; tag-based discovery or search; paid or boosted tags; per-community tags of
one user; tag edits reaching people outside the community at once (the server's backlog: they
catch up on the next user object).
