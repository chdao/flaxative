# Importing a Discord server template — design

Issue: #1533. Decided by Charles on 2026-12-01 ("Lets do the link then. That would be a neat
feature"), which reverses decision D6 of the server administration part 2 spec
(`2026-12-01-fluxer-native-server-admin-part2-design.md` on `spec-admin-part2`, row 41: "not
planned"). That line is not changed on this branch; it should be when part 2 is merged.

## 1. What the user gets

In "Add a community" a third, wide tile: **Import Discord template**. The user pastes a template
link (`https://discord.new/<code>`, `https://discord.com/template/<code>`, the API form) or the
bare code and presses **Next**. Only then the client asks for the template's public document,
once, and shows a **preview**: the template's name and counts, the channels as a channel list
would show them, the roles highest first with their colours, and a **Left out** list (channel
types Fluxer does not have, permissions Fluxer does not have, counts over Fluxer's limits,
shortened names and topics, overwrites for single members, what a template never holds). Under
it the new community's icon and name (the source server's name to start with). **Create
community** creates it; nothing exists before that press.

## 2. How the original does it (fork `charles/fluxer`, `origin/main`)

- **Client** — `fluxer_app/src/features/guild/components/modals/add_guild_modal/
  TemplateImportForm.tsx`, `shared.ts` (`parseTemplateCode`, `mapTemplateChannelTypeToFluxer`,
  `isTemplateEveryoneRole`), `LandingView.tsx` (the tile). Three steps: URL → (JSON paste) →
  create. In the desktop app the template is fetched by the main process; in a browser the user
  opens `https://discord.com/api/guilds/templates/<code>` and pastes the JSON. The create step
  shows counts only ("3 text channels, 1 voice channel, 2 categories, 4 roles") and sends
  `POST /guilds {name, icon?, template: serialized_source_guild}`.
- **Desktop fetch** — `fluxer_desktop/src/main/OtherPlatformTemplateIpc.ts` and
  `packages/desktop_ipc/src/OtherPlatformTemplateContract.ts`: code `^[A-Za-z0-9]{1,64}$`; fixed
  origin `https://discord.com` and path `/api/v10/guilds/templates/`; `credentials: 'omit'`,
  `cache: 'no-store'`, `redirect: 'error'`; a generic Chrome user agent; 15 s timeout; body cap
  4 MiB (by `Content-Length` and while reading); 404 → not found, 429 → rate limited, other
  failures → the paste fallback.
- **Server** — there is **no server route that fetches from Discord**. The server takes the
  document in `POST /guilds` (`GuildRequestSchemas.ts` `template: TemplateSerializedGuild`;
  `GuildTemplateSchemas.ts`) and builds everything in that request
  (`fluxer_api/src/api/guild/services/data/GuildOperationsService.ts` `buildTemplateEntities`,
  `TemplateChannelImport.ts`): roles, channels, role overwrites, forum settings, the system
  channel, the guild's verification, notification, content filter, AFK and system channel
  settings (clamped). The vendored OpenAPI (`crates/fluxer-proto/spec/openapi.json`) has
  `GuildCreateRequest.template` and the `Template*` schemas.

So the client has to contact Discord itself (one request), and the creation is one request.

## 3. Approaches

1. **Mirror the original (chosen).** Fetch the document from the client, then one
   `POST /guilds` with `template`. The server does the building, atomically from the user's
   point of view (it writes the template's rows before the guild row, so a refused request
   leaves no community). Same mapping as every other Fluxer client.
2. **Create step by step from the client** (`POST /guilds`, then roles, channels, overwrites one
   call each). Rejected: dozens of requests, rate limits, real partial results on failure, and a
   second mapping to keep equal to the server's.
3. **A server route that fetches from Discord.** Would keep the client off Discord entirely, but
   there is none, the server is not changed from this repository, and it would make the server
   contact Discord for anyone. Not done; noted as an open question.
4. **Paste only** (part 2 spec's D6 alternative). Kept as the fallback, not the main path.

## 4. The request to Discord (privacy and safety)

- Made **only** when the user presses Next (or Enter in the field) with a link that parses; never
  while typing, never on opening the view, never again for the preview or the creation.
- The code is checked against `^[A-Za-z0-9]{1,64}$` (`TemplateCode::new`) before anything is
  sent, and checked again in the fetch. A link is accepted only for the hosts `discord.new`,
  `www.discord.new`, `discord.com`, `www.discord.com`, with no port, no credentials and exactly
  the paths `/<code>`, `/template/<code>`, `/api[/v<n>]/guilds/templates/<code>` (query and
  fragment ignored). Everything else is refused before any request
  (`template_import::parse_template_link`). The address is the fixed base plus the code, so the
  user's text can never choose the host, the path or a query.
- The request has its own `reqwest` client (`fluxer_platform::template::ReqwestTemplateHttp`),
  never the API client: no token, no cookie store, no Fluxer or Flaxative user agent (a generic
  browser one, as the original), `Accept: application/json`, no body.
- **No redirect is followed** (`Policy::none()`); a 3xx is a failure (the paste fallback).
- The answer is read up to **4 MiB** (refused by `Content-Length`, else as soon as the bytes
  pass it); 15 s for the whole request.
- `--devserver` swaps the base for the devserver's loopback copy (`http://127.0.0.1:<port>/
  _templates/`); `TemplateEndpoint::loopback` refuses anything that is not a loopback `http`
  base. No test contacts Discord; the address is checked through a fake HTTP layer.
- Discord sees the user's IP address, as any website does; the link view says so.
- Nothing logs the code above debug, the address or the document.
- API version: the brief said `v9`; the original's desktop app uses `v10`, and so does this
  client (both serve the same document).

## 5. Reading the document (hostile input)

`fluxer_proto::models::TemplateDocument::parse` reads the JSON tolerantly by hand: any field may
be missing, `null`, of another type; ids may be numbers or digit strings; overwrite types
`0`/`1`/`"role"`/`"member"`; permissions as strings or numbers (`permissions_new` first). An
entry without a usable id (or type, for a channel) costs that entry and is counted. Bounds:
1000 channels, 500 roles, 500 overwrites and 100 forum tags per channel are read, the rest only
counted; texts are cut at 8192 characters; the JSON reader's depth limit refuses deep nesting
without recursion trouble; the cap of §4 bounds the rest. It never panics (tests feed every value
type into every field).

## 6. The mapping (`fluxer_core::template_import::plan`)

The server's rules, so the request is always inside the server's schema (one bad field would
refuse the whole template):

| Template | Fluxer | Note |
| --- | --- | --- |
| text (0), announcement (5), category (4), voice (2), forum (15), media (16) | same type | |
| stage (13) | voice (2) | listed: "stage channels will be created as voice channels" |
| any other type (threads, directory 14, DMs, unknown) | left out | listed by name (first five) and count |
| channel name | name, cut to 100 UTF-16 units (never inside a character) | empty → the server's default name |
| topic | cut to 1024 (text, voice, announcement) or 4096 (forum, media) | the server's `clipTemplateTopic` |
| position | position, clamped to 0..2³¹−1 | |
| parent | kept only when it is a category that is sent and the channel is not a category | so no cycle can reach the server; others are "placed outside any category" |
| nsfw | nsfw | |
| slow mode | `rate_limit_per_user`, at most 21600 s | lowered values listed |
| bitrate, user limit | voice channels only | the server caps the user limit at 99 |
| forum tags, default reaction, sort order, layout, tag setting, flags | forum and media only; tags ≤ 100, names ≤ 100, unicode emoji only | the server validates the rest |
| thread defaults (auto-archive, thread slow mode) | text, announcement, forum, media | |
| role named `@everyone` (else id `0`) | the community's `@everyone` permissions | name not changed |
| other roles | roles, in the document's order (the server numbers positions from it, lowest first); name ≤ 100, colour 0..0xFFFFFF, hoist, mentionable, unicode emoji ≤ 64 | the preview lists them highest first |
| permission bits | kept when Fluxer has the same permission at the same bit (all of Fluxer's but 53 `UPDATE_RTC_REGION` and 54 `VIEW_CHANNEL_MEMBERS`, which Discord does not have) | bits Fluxer lacks are taken off and named: View server insights (19), Use application commands (31), Request to speak (32), Manage events (33), Use activities (39), View monetization analytics (41), Create events (44), Send voice messages (46), Set voice channel status (48), Create polls (49), Use external apps (50), unknown bits counted |
| role overwrite (type 0) | overwrite, allow/deny reduced as above; one per role (a later one replaces); `@everyone`'s under id `0` | at most 250 |
| overwrite for a member (type 1) | left out | listed |
| overwrite for a role the template lacks, or of another type | left out | listed |
| system channel | kept when it is a text or announcement channel that is sent | else the server takes the first text channel, or makes `general` |
| verification level, notifications, content filter, AFK timeout, system channel flags | sent as they are | the server clamps them |
| repeated ids | the first kept | the server refuses repeated ids |
| a permission value that cannot be read | read as none | counted under "Left out" ("permission values that couldn't be read") |
| over 500 channels / 250 roles | the first ones kept (`@everyone` always) | listed |

**Powerful permissions for everyone** (review of #1533). When `@everyone`'s role or any
`@everyone` channel overwrite allows one of Administrator, Manage community, Manage roles,
Manage channels, Kick members, Ban members, Manage webhooks, Use @everyone/@here and @roles,
Manage messages or Time out members (`template_import::POWERFUL`, named as the role editor
names them), the preview says so above the list, in the theme's warning colour: "Everyone who
joins will have: …", with a checkbox **Remove these from @everyone**, on by default, which takes
those bits off `@everyone`'s role and off the allow of `@everyone`'s overwrites before sending
(`ImportPlan::request_for`). Other roles keep their permissions; those with Administrator are
named ("Roles with Administrator: …"). Devserver code `flaxdanger`.

Two differences from the server, both on the safe side: bits 53 and 54 are never set from a
template (the server would set them), and bits Fluxer lacks are named in the preview (the server
drops them silently). A template never holds messages, members, emoji, stickers or the server's
icon; the preview says so on its last line.

## 7. The flow (store and views)

`AddGuildStep::Import`, held in `invites::AddGuild::import` (`TemplateImport`):

1. **Link** — the field, its refusal under it, a note ("Next asks Discord for this template's public outline once. Discord sees your IP address, as any website does. No account data is sent. You'll see what will be created before anything is."), Back, Next. Next with a bad link: "Enter a valid Discord
   template URL or code.", nothing sent. Next with a good one: `ApiRequest::FetchTemplate {code}`,
   Next disabled while it is out.
2. **Answer** (`ApiResult::TemplateFetched`, always an answer, a failure included):
   - the document → the preview;
   - 404 → "We couldn't find that Discord template. Check the link and try again.";
   - 429 → "Discord is limiting template lookups right now. Try again in a moment.", and Next
     sends nothing until the answer's `Retry-After` (or its body's `retry_after`; default 10 s,
     at most 5 minutes) has passed (a store timer);
   - too large, unreadable → their words under the field;
   - no answer, another status, a redirect → the **paste fallback** (the original's JSON step):
     "Open template document" opens the template's own address in the browser, "Paste from
     clipboard" reads the clipboard whole (iced's clipboard, as the composer does: a field would
     draw megabytes) and reads it as a document.
3. **Preview** — see §1; Back returns to the link (or the paste view), keeping the link.
4. **Create** — one `ApiRequest::CreateGuild {name, icon, template}`; the button and Back are
   held and "Creating the community and everything in it…" shows while it is out.
5. **Outcome**:
   - the answer, then the community's `GUILD_CREATE` (either order): when it holds at least the
     planned channels (plus the text channel the server adds when none was sent) and roles
     (`@everyone` included), the modal closes and the community opens on its system channel;
   - when it holds less (an older server that ignores `template`, or one that stopped halfway):
     the modal stays and says "The community was created, but not everything in the template is
     in it: N of M channels and R of S roles (@everyone included)." with **Go to community**;
     nothing is sent again;
   - a refusal with an answer (4xx, 5xx): "The community wasn't created: <the server's words>
     Nothing was created, so you can try again." (the server builds everything in that request);
   - no answer (network, timeout, an unreadable 2xx): "The server didn't answer, so the community
     may or may not have been created. Check your community list before trying again." Create
     stays disabled for that preview (Back clears it).

No silent partial result: every end is one of these.

**Rate limits.** One request to Discord per press, none while one is out or after a 429 until
its wait; one request to Fluxer per creation (the API client's own 429 handling applies; a 429
that comes back is "too many requests right now").

## 8. Where the code is

| Crate | What |
| --- | --- |
| `fluxer-proto` `models::template` | `TemplateCode`, `TemplateDocument::parse` (tolerant, bounded), the `TemplateSerializedGuild` family, `TemplateFetchError`; `GuildCreateRequest.template` |
| `fluxer-core` `template_import` | link parsing, the mapping and the preview's model, the import's state; `invites.rs` the steps; `ApiRequest::FetchTemplate`, `ApiResult::TemplateFetched` |
| `fluxer-platform` `template` | `TemplateHttp` (the trait tests fake), `ReqwestTemplateHttp`, `TemplateEndpoint` (Discord's, or a loopback one), `fetch_template` |
| `apps/fluxer` `template_rt` | the lookup the account links carry; `Runtime::with_template_http` for tests; `--devserver` points it at the devserver |
| `fluxer-devserver` `templates` | `GET /_templates/{code}` (`flaxdemo`, `flaxhostile`, `flaxpartial`, `flaxrefused`, `flaxhuge`, `flaxslow`, `flaxbroken`, `flaxmoved`, `flaxdown`, else 404) and `POST /guilds` with `template` |
| `fluxer-ui` `modals/add_guild.rs` | the tile and the three views; the paste request |

## 9. Tests

- `fluxer-proto/tests/templates.rs`: the code pattern; the fixture; tolerance; refusals; deep
  nesting; bounds; the request's shape. `spec_contract.rs`: the request against the vendored
  schemas.
- `fluxer-core/tests/template_import.rs`: links accepted and refused (look-alike hosts, ports,
  credentials, other paths, encoded slashes); every channel type; permission bits; overwrites;
  role order and `@everyone`; lengths; a hostile document; any value in any field; the store's
  steps: nothing before Next or for a bad link, one lookup, the preview, each failure and the
  paste fallback, the rate-limit wait, the paste, one create request, the check of the new
  community, the partial and failed outcomes.
- `fluxer-platform/tests/template_fetch.rs`: through a fake HTTP layer, the only address ever
  asked is `https://discord.com/api/v10/guilds/templates/<code>`; each status; the loopback
  guard; through the real client on a local server, no `Authorization`, `Cookie` or `Referer`,
  the generic user agent, a redirect not followed (the other server sees nothing), the cap.
- `fluxer-devserver/tests/templates.rs`: each test code; `POST /guilds` building and refusing.
- `apps/fluxer/tests/template_import_e2e.rs`: the whole client on the devserver: a refused link
  sends nothing; one lookup of exactly the devserver's template address; the community with its
  categories, channels, overwrites and roles from one request; refused and partial outcomes; a
  rate-limited lookup.
- `fluxer-ui/tests/template_import.rs` (behaviour) and the goldens `add_guild_landing`,
  `add_guild_template_link`, `add_guild_template_paste`, `add_guild_template_preview`,
  `add_guild_template_left_out`, `add_guild_template_partial` (lavapipe, docker image
  `fluxer-native-shots:u2204`).

## 10. Open questions for Charles

1. The client contacts discord.com (one GET, on the user's press). Alternative: a server route on
   the fork that fetches the template, so the client never does (the server would then contact
   Discord for every user who imports). Keep the client-side fetch?
2. Should the preview let the user untick parts (roles, channels) before creating? Not built:
   the original has no such step.
3. The tile names Discord in plain text, as the original does (no logo or artwork). Fine?
