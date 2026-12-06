# Community tags acceptance

A community sets a short tag (one to four letters or digits) with a small badge, and a member
wears one community's tag after their name, in every community and in DMs (#1530; spec
`docs/superpowers/specs/2026-11-30-fluxer-native-guild-tags-design.md`; Charles, 2026-11-29:
"We also need to start working on tags like on Discord", 2026-11-30: "Lets do the community
tags"). The feature list and strings are in `docs/parity/member-cosmetics.md` ("Community
tags").

**Result: not accepted yet.** Both halves are built and tested without the live instance.

- **Server:** fork `charles/fluxer` branch `feat-guild-tags`, head `fbd71de2e` (on main
  `27016e2bf`), **not merged, not deployed**. Its deploy notes are `.forgejo/DEPLOY-guild-tags.md`
  on that branch.
- **Client:** branch `feat-guild-tags` of `charles/fluxer-native`, from `settings`.

## What the automated suite covers

Everything runs against checked-in fixtures and `fluxer-devserver` (`guild_tags` scenario); no
test contacts `fluxer.forked.io`.

- The wire: the fork's `packages/constants/fixtures/guild_tags/`, vendored byte for byte under
  `fixtures/guild_tags/` (`SOURCE`, checked by `fixtures_match_source`); the OpenAPI document
  from the same commit; every shape, and absent, `null` and malformed tags
  (`crates/fluxer-proto/tests/guild_tags.rs`).
- The text rule on the fork's own table, every accepted and refused row with its reason, and the
  order of the checks (`the_text_rule_matches_the_server_table`).
- The store (`crates/flaxative-core/tests/guild_tags.rs`): only a live READY grants the capability;
  no tag request and no bit 3 leaves without it; a payload's tag is not drawn without it; whole
  users without the key wear none, a presence with only an id keeps the tag, the own user keeps
  its tag when the key is missing; a held community's own tag wins over a user's copy;
  `GUILD_TAG_UPDATE`; the hide bit; the machine switch; the card fetched once with its states;
  wearing and its refusals; the selector's `GET /users/@me/guild-tag`; saving and removing a
  community's tag; the Moderation switch.
- The views (`crates/flaxative-ui/tests/guild_tags.rs`): the chip after its name on the name's line
  in the cozy and compact headers, the member list, the user panel, the voice rows, the DM list,
  the friends page and the profile; 18 or 16 px; the name cut first, then the chip dropped; the
  member list's rows unchanged; hostile texts bounded; the card's states and buttons; the Tag
  tab's refusals and its badge pictures; the Profile selector; a long name in a narrow compact
  row and friends row (cut, then the chip dropped); a paragraph break in a tagged DM name and in
  the card's community name (one line, #1363); the Accessibility switch and its settings search
  row only with the capability.
- Goldens (lavapipe): `guild_tags_channel` (Dark and Light), `guild_tags_compact`,
  `guild_tags_hidden`, `guild_tags_card`, `guild_settings_tag`, `settings_profile_community_tag`.
  No existing golden changes: `settings_accessibility` has no capability and so no switch.
- Enlarged stills for judging the look: `~/Pictures/flaxative-previews/guild-tags-*.png`
  (`guild-tags-zoom.png`: four member rows with chips at 3×; `guild-tags-headers-zoom.png`:
  message headers at 3×).

## Charles's checklist (once the server half is deployed)

1. As the owner of a community, Community settings → Tag: type a tag (try `CUBE`, then `a b`
   and `1⃣`: the line under the field names the refusal), pick a badge (an emoji or one of the
   community's own), pick a non-expiring invite, Save. The preview chip matches.
2. Settings → My Profile → "Community tag": pick that community. Your name in the member list,
   your messages, the user panel and voice rows shows the chip; with a narrow window the name is
   cut first and the chip goes last.
3. From another account in another community, your chip shows there too; clicking it opens the
   card with "Join"; from inside the community it says "Go to community".
4. Edit the tag: every chip changes without a reload. Remove it: the chips go, and setting a tag
   again does not put it back on anyone until they choose it.
5. Community settings → Moderation → "Show other communities' tags" off, Save: only that
   community's own tag is shown inside it.
6. Accessibility → "Show community tags" (shown only on a server with community tags) off: no
   chip anywhere on this machine.
7. Hide your profile (or restrict it): others stop seeing your chip; My Profile still shows your
   choice checked.
8. On a client without the feature, or before the deploy, nothing of the above shows.

## Open issues

- The fork branch is unmerged: re-vendor its fixtures and OpenAPI from the fork's main after the
  merge (`fixtures/guild_tags/SOURCE`, `crates/fluxer-proto/spec/SOURCE`).
- The client's text check is a hint without Unicode's tables (spec §2); the server decides. It
  joins Indic conjuncts as the server's ICU does (GB9c, `क्षत्रिय` is three characters); the
  fork's `text_validation.json` has no row for that yet (a server-side addition), and whether to
  use `unicode-segmentation` (already in `Cargo.lock`) instead is Charles's call.
- "Community tag" is not in the settings search (parity, "Community tags").
- Tag edits reach people outside the community only on the next user object (the server's
  backlog item "Tag edits reaching people outside the community at once").
