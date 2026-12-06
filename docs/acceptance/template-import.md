# Discord template import acceptance

"Add a community" can build a new community from a Discord server template link (#1533; spec
`docs/superpowers/specs/2026-12-01-fluxer-native-discord-template-import-design.md`; Charles,
2026-12-01: "Lets do the link then. That would be a neat feature"). The feature list is the
"Add a community" rows of `docs/parity/dailyuse.md` and row 41 of `docs/parity/serveradmin.md`.

**Result: not accepted yet.** Built and tested without the live instance and without contacting
Discord.

- **Client:** branch `feat-template-import` of `charles/fluxer-native`, from `settings`.
- **Server:** nothing to change. The fork's `POST /guilds` already takes `template`
  (`GuildTemplateSchemas.ts`, `GuildOperationsService.buildTemplateEntities`), and the deployed
  server's OpenAPI document (vendored) has it.

## What the automated suite covers

Everything runs against fixtures, a fake HTTP layer, local test servers and `fluxer-devserver`;
no test contacts `fluxer.forked.io` or any Discord host.

- The document (`crates/fluxer-proto/tests/templates.rs`): the code pattern; the hand-written
  fixture `fixtures/templates/study_group.json`; every field of another type, missing or `null`;
  what is not a template; nesting 100,000 deep; the read limits; the request's shape, and in
  `spec_contract.rs` against the vendored schemas.
- The mapping and the steps (`crates/flaxative-core/tests/template_import.rs`): accepted and refused
  links (look-alike hosts, ports, credentials, other paths, encoded slashes); every channel type; permission bits (Fluxer's 53 and 54 never set; Discord's
  extra bits named); overwrites; role order and `@everyone`; names and topics cut in UTF-16
  units; a hostile document of 2,000 channels with a parent cycle, repeated ids, unknown types
  and roles past the limit; any value in any field; nothing sent before Next or for a refused
  link; one lookup; each failure, the paste fallback and the 429 wait; one create request; the
  check of what the new community holds; partial, refused and unanswered creations.
- The lookup (`crates/flaxative-platform/tests/template_fetch.rs`): through a fake HTTP layer the
  only address ever asked is `https://discord.com/api/v10/guilds/templates/<code>`; each status;
  the devserver guard; through the real client on a local server: no `Authorization`, `Cookie`
  or `Referer`, the generic user agent, a redirect not followed (the target sees nothing), the
  4 MiB cap.
- The devserver (`crates/fluxer-devserver/tests/templates.rs`) and the whole client on it
  (`apps/flaxative/tests/template_import_e2e.rs`): a refused link sends nothing; exactly one lookup
  of the devserver's template address; the community built by one request with its categories,
  channels, overwrites and roles, opened on its announcements channel; the refused and partial
  outcomes; a rate-limited lookup.
- The views (`crates/flaxative-ui/tests/template_import.rs`): the tile, the link view and its note,
  Next held while empty or out, the refusal under the field, the paste fallback (the clipboard is
  read once, the document never drawn), the preview's rows, indents, role dots and fixed box,
  the card on screen, progress, outcomes, a hostile template bounded.
- Goldens (lavapipe, docker image `fluxer-native-shots:u2204`): `add_guild_landing` (redrawn:
  the new tile), `add_guild_template_link`, `add_guild_template_paste`,
  `add_guild_template_preview`, `add_guild_template_roles`, `add_guild_template_left_out`,
  `add_guild_template_partial`. Copies: `~/Pictures/flaxative-previews/template-import-*.png`.

## Try it offline

`cargo run -p flaxative -- --devserver dailyuse`, the rail's "+", "Import Discord template", then
one of the devserver's codes: `flaxdemo` (the study group), `flaxpartial` (the server builds half),
`flaxrefused` (the server refuses), `flaxhostile`, `flaxslow` (429), `flaxdown` (503: the paste
fallback), `flaxmoved` (a redirect: the paste fallback), `flaxhuge` (too large), `flaxbroken`,
or anything else (not found).

## Charles's checklist (on the real instance)

1. In Discord's web app, make (or pick) a server template and copy its `discord.new` link. In
   Flaxative: "+" → "Import Discord template" → paste → Next. The preview lists the channels,
   roles and what is left out. Nothing exists yet in your community list.
2. Change the name, optionally pick an icon, "Create community". The community opens on its
   system channel. Check the categories and channels, their order, a private channel's
   overwrites (Channel settings → Permissions), the roles' colours, hoist and permissions.
3. Paste a link that is not a template's (`https://example.com/x`): the refusal shows under the
   field.
4. Offline (network off), Next: the paste fallback. "Open template document" opens the
   template's address in the browser; copy its whole page, "Paste from clipboard": the preview.
