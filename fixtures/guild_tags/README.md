# Community tag wire shapes and cross-seam fixtures

Server half of community tags (charles/fluxer-native#1530). Files here are read by tests on both sides of a seam, so
that one side cannot change its half alone; the client vendors them byte for byte (as it does `../flag_banners/`).
Every JSON file is parsed with its schema by `packages/schema/src/domains/guild/GuildTagSchemas.test.ts`
(`fixtures_parse_with_the_schemas`). The ids are made up. All non-ASCII characters are written as `\u` escapes.

The full prose is the docs page `fluxer_docs/src/content/docs/http-api/guild-tags.mdx`. This README is the short
contract.

## Capability

- Discovery: `features.guild_tags: true` (`discovery_features.json`). False or missing: no route below exists.
- READY: `gateway_features` lists `guild_tags` (`ready_gateway_features.json`) only when the API behind this gateway
  serves the routes (the API's session data names it in `enabled_gateway_features`) and the instance has not turned it
  off for everyone. A client sends a tag request, and reads `tag` on users and guilds, only after its current
  connection's READY listed it. Without it, a `tag` key on a payload is ignored.
- Limit key `feature_guild_tags` (default 1) and trait `no_guild_tag` decide whether a user may PUT ON a tag
  (`403 MISSING_PERMISSIONS` otherwise). Taking one off is always allowed. When the limit is 0 in every rule, discovery
  and READY leave the capability out, and user objects carry no `tag`.

## Text rule

`validateGuildTagText` in `packages/constants/src/GuildTagConstants.ts`, and the table `text_validation.json`
(`accepted[].input` -> stored `accepted[].text`; `refused[].input` -> `refused[].reason`):

1. at most 64 UTF-16 code units as sent; then normalised to NFKC (case kept, nothing trimmed);
2. no default-ignorable code point (zero-width space/joiner, bidi controls, variation selectors, soft hyphen, Hangul
   fillers...) and no Cc, Cf, Cs, Co or Cn code point anywhere;
3. 1 to 4 graphemes (extended grapheme clusters);
4. no enclosing mark (Me: keycaps `1\u20e3`, circles `A\u20dd`) and no combining overlay (U+0334-U+0338,
   U+20D2-U+20F0: `a\u0336`) anywhere (`enclosing_or_overlay_mark`);
5. each grapheme starts with a letter or number (L*, N*) and continues with letters, numbers or marks of category Mn or
   Mc, at most 5 code points in all (`grapheme_too_long`) and at most 3 marks (`too_many_marks`; three because pointed
   Hebrew and Tibetan stacks need them).

The "unassigned" (Cn) check depends on the Unicode version of the runtime, so a client may disagree on a code point
assigned recently: **the server's answer is final**; a client's own check is only a hint.

So spaces, punctuation, symbols and every emoji are refused, and a mark alone is refused. Tags are not unique.

## Objects

- **Badge**: `{"emoji_id", "emoji_name", "animated"}` for one of the community's own custom emoji (`emoji_name` is its
  name, `animated` whether it is animated; clients show it still), or `{"emoji_name"}` alone for a Unicode emoji. A
  badge with `emoji_id` is custom; without it, `emoji_name` is the Unicode emoji. `null` when the tag has no badge.
- **Guild tag** (`guild_tag.json`, `guild_tag_unicode_badge.json`, `guild_tag_no_badge.json`):
  `{"text", "badge": Badge|null, "invite_code"?: string}`. `invite_code` is present only when set.
- **Guild object**: `tag: GuildTag | null`, ALWAYS sent (null included), because the gateway and clients merge a
  `GUILD_UPDATE` into the guild they hold (`guild_with_tag.json`, `guild_without_tag.json`). Only members receive the
  guild object, so `invite_code` is visible to members.
- **User tag** (on users): `tag: {"guild_id", "text", "badge": Badge|null}` (`user_with_tag.json`,
  `member_with_tag.json`). The text and badge are the community's CURRENT tag, resolved when the user object is built;
  nothing is copied per user. A user whose community is unavailable (see the tag card below) carries no `tag`. An edit of the tag keeps its wearers; a tag
  removed and then set again does not: its earlier wearers wear nothing until they choose it again (their own
  `USER_UPDATE` and member updates follow from the removal walk).

## Where users carry `tag`

A user object of a user who wears a tag carries `tag`; a user who wears none has no `tag` key (absent = none) in:
guild member objects (`GET` member routes, member search, `GUILD_MEMBER_ADD`, `GUILD_MEMBER_UPDATE`, READY's guild
members and users, member list and member chunk events, voice states' members), message `author`, `mentions` and
`referenced_message` (every message route and `MESSAGE_CREATE`/`MESSAGE_UPDATE`), reaction user lists, DM and group
DM `recipients`, relationships, and user profiles (`GET /users/{u}/profile`'s `user`).

The current user's own object (`GET /users/@me`, READY's `user`, `USER_UPDATE`) carries `tag` as an object or `null`
(`null` = none). Two exceptions:
- READY's `user` and `USER_UPDATE` carry `null` while the user's profile is hidden or restricted (the gateway publishes
  them to others): others see no tag then. `GET /users/@me` and `GET /users/@me/guild-tag` still answer the user's
  choice, so a settings screen reads those.
- When the server could not read tags (a storage failure), the key is LEFT OUT on these three (never `null`): keep the
  tag held. On every other user object a failure looks like "none" (no key).
Other routes that answer the current user's object (`PATCH /users/@me`...) leave it out: keep the one held.

A user whose profile is hidden or restricted, or whose account is deleted, carries no `tag` on any user object others
receive (members, messages, profiles, DMs, relationships, presences).

`PRESENCE_UPDATE`'s `user` never carries `"tag": null`. When it is a whole user (it has `username`), read it as any
other user object: `tag` present = worn, no `tag` key = none. When it has only `id` (an offline presence, a thread
member's presence), it says nothing about the tag: keep the one held.

Routes not listed (OAuth2 user info, invite `inviter`, webhook `user`, admin routes) never carry `tag`; do not read its
absence there as "none".

## Routes

| Route | Body | Answer | Who |
| --- | --- | --- | --- |
| `PUT /guilds/{g}/tag` | `set_tag_request.json`, `set_tag_unicode_request.json`: `{"text", "badge"?: {"emoji_id"} \| {"emoji_name"} \| null, "invite_code"?: string \| null}` (replaces the whole tag) | 200 GuildTag | `MANAGE_GUILD` |
| `DELETE /guilds/{g}/tag` | none | 204 (also when there was none) | `MANAGE_GUILD` |
| `PUT /users/@me/guild-tag` | `wear_request.json` `{"guild_id"}`, `wear_clear_request.json` `{"guild_id": null}` | 200 `wear_response.json` / `wear_cleared_response.json` `{"tag": UserTag \| null}` | the user |
| `GET /users/@me/guild-tag` | none | 200 `{"tag": UserTag \| null}` | the user |
| `GET /guild-tags/{g}` | none | 200 `tag_card.json`, `tag_card_without_invite.json` `{"guild_id", "name", "icon", "tag": {"text", "badge"}, "invite_code"?}` | any logged-in user |

Errors:
- `PUT /guilds/{g}/tag`: `text` against the rule -> `400 INVALID_FORM_BODY`, `text: INVALID_FORMAT`; `badge.emoji_id`
  not a custom emoji of THIS community -> `badge.emoji_id: CUSTOM_EMOJI_NOT_FOUND`; `badge.emoji_name` not a single
  Unicode emoji -> `badge.emoji_name: NOT_A_VALID_UNICODE_EMOJI`; both keys in `badge` -> `badge:
  INVALID_FORMAT` (an empty `badge` object is read as no badge); `invite_code` not an invite of this community that never expires and has no use limit ->
  `invite_code: INVALID_FORMAT`. No `MANAGE_GUILD` -> `403 MISSING_PERMISSIONS`. More than 6 sets and removals per
  community per 10 minutes -> `429 RATE_LIMITED`.
- `PUT /users/@me/guild-tag`: not a member of `guild_id` (or no such community) -> `404 UNKNOWN_GUILD`; the community
  has no tag -> `400 INVALID_FORM_BODY`, `guild_id: INVALID_FORMAT`; the feature off for the user or the trait
  `no_guild_tag` -> `403 MISSING_PERMISSIONS` (only when putting one on). Route rate limit `429`.
- `GET /guild-tags/{g}`: no such community, no tag, or a community that is unavailable (guild features
  `UNAVAILABLE_FOR_EVERYONE`, `UNAVAILABLE_FOR_EVERYONE_BUT_STAFF` or `UNAVAILABLE_HIDDEN`: an enforcement, or a deletion
  pending) -> `404 UNKNOWN_GUILD` (the same answer: nothing tells them apart). Route rate limit `429`. The card's `icon`
  follows the guild object's rule (an animated hash `a_...` is answered without its `a_` unless the community has
  `ANIMATED_ICON`).

A badge whose custom emoji is deleted later is dropped (`badge: null`). An `invite_code` whose invite is deleted later is
dropped. The community's audit log records sets and removals as `GUILD_UPDATE` entries with the changed keys among
`tag_text`, `tag_badge_emoji_id`, `tag_badge_emoji_name`, `tag_invite_code`.

## Events

- `GUILD_TAG_UPDATE` `{"guild_id", "tag": {"text", "badge"} | null}` (`guild_tag_update_event.json`,
  `guild_tag_update_removed_event.json`): ONE event, sent to the community (every session of every member, passive
  sessions included) when its tag is set, changed or removed, together with a `GUILD_UPDATE` whose guild carries the
  new `tag`. There is no event per wearer.
- **Client rule (authoritative copy):** when you hold the guild object of a user's `tag.guild_id` (you are a member),
  render that user's tag from the guild's `tag` (`text`, `badge`; `null` = show nothing) rather than from the text and
  badge on the user object, and apply `GUILD_TAG_UPDATE` the same way. The gateway keeps member copies built when a
  community was loaded, so a user object can carry the text from before an edit; the guild object is always current.
  Only when you do not hold that guild do you show the text and badge from the user object.
- A user who puts on, changes or takes off their tag, or loses it (left the community, the community removed its tag
  or was deleted, an admin cleared it): `USER_UPDATE` to their own sessions (`tag` object or `null`), a
  `PRESENCE_UPDATE` to those who receive their presence (whole `user`: `tag` when worn, no key when none), and a `GUILD_MEMBER_UPDATE` in each community
  they are in (exactly as an avatar change). For a removal or deletion these come from a background walk over the
  community's wearers, 100 at a time.
- Viewers who are not members of the tag's community receive no `GUILD_TAG_UPDATE`: after an EDIT (not a removal) they
  see the new text when they next receive the wearer's user object built by the API; the tag card
  (`GET /guild-tags/{g}`) is always current.

## Community switch: hide other communities' tags (client-enforced)

`nameplate_flags` bit 3 (8, `HIDE_OTHER_TAGS`), set with `nameplate_flags_mask` containing 8
(`patch_hide_other_tags_request.json`; masks 1, 4, 5, 8, 9, 12, 13 are accepted). A request without a mask still sets
bit 0 only (`patch_legacy_request.json`). Inside a community with bit 3 set, CLIENTS do not show tags whose `guild_id`
is not that community on its member list, its messages and its voice rows. The server does NOT strip `tag` from
payloads: a user object is shared across contexts (READY deduplicates users across communities, a presence or
`USER_UPDATE` updates the one copy a client holds, the gateway caches members per community), so per-community
stripping cannot be made reliable. The guild object carries the bit in `nameplate_flags`.

## Privacy

Wearing a tag shows everyone who can see the user that they are a member of that community. Setting a tag makes the
community's name, icon, tag and invite code (if set) readable by every logged-in user of the instance through the tag
card.
