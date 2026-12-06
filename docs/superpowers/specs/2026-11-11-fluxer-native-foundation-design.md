# Fluxer Native — sub-project 1: Foundation

Date: 2026-11-11
Status: approved in conversation section by section (Charles, 2026-11-11); awaiting review of this written spec
Program context: `2026-11-11-fluxer-native-program-overview.md`

## 1. Goal and success criteria

Foundation delivers a usable read-mostly client and the structure every later sub-project
slots into: log in, see guilds and channels, read messages live, send plain-text messages,
with the full settings skeleton, the parity list, CI on both OSes and release artifacts.

Success is the acceptance list in §9. Everything deferred from Foundation has a named
owner in the program overview; nothing is dropped.

### What Charles said (requirements)

- Full replacement of the Electron app, Windows and Linux, everything working eventually.
- Separate repo depending on the fork's crates by pinned git revision.
- `iced`, chosen for translating well between Windows and Linux.
- Repo set up for a solid workflow with maximum agents in parallel.
- All settings and all fork additions (mainly the soundboard) must make it through.
- The feel of the app must be very, very similar to the original.

### Assumptions (mine, correctable)

- The client targets the fork instance first but speaks the upstream protocol.
- Reference Linux machine: KDE on Wayland, NVIDIA RTX 5090 + AMD iGPU, Rust 1.93.
- Windows target is x64, Windows 10 and later, MSVC toolchain.
- English strings only in Foundation, held in one table so translation later is data work.

## 2. Repository and workspace layout

Repo `charles/fluxer-native` (private, Forgejo), local `~/src/fluxer-native`.

```
Cargo.toml                 # workspace
rust-toolchain.toml        # pinned stable (1.93 at time of writing)
CLAUDE.md                  # agent contract (see §7)
crates/
  fluxer-proto             # generated REST types + hand-written gateway types; pure data
  fluxer-api               # REST client (reqwest/rustls)
  fluxer-gateway           # WebSocket client: lifecycle only
  fluxer-core              # app state + reducers; headless, deterministic
  fluxer-ui                # iced application: screens, widgets, theme
  fluxer-platform          # thin adapters over the fork's native crates (notifications now;
                           # portals/audio/capture in later sub-projects, one module per OS)
  fluxer-devserver         # dev/test-only: serves recorded fixtures over HTTP + WebSocket
  xtask                    # repo tasks: ci, gen-theme, vendor-spec, parity-check, package
apps/
  fluxer                   # the binary: wiring, config, logging, panic hook, effect runtime
fixtures/                  # recorded gateway/REST traffic (scrubbed), golden screenshots
docs/
  parity/settings.toml     # settings parity list (generated once, then maintained)
  superpowers/specs|plans  # design specs and implementation plans
.forgejo/workflows/        # ci.yaml, release.yaml
```

Invariants enforced by review and, where possible, by `cargo deny`'s ban list and
`xtask ci`:

- `fluxer-core` has no dependency on `iced`, `wgpu`, `winit`, `reqwest` or `tokio-tungstenite`.
- `fluxer-ui` performs no I/O; it emits `CoreEvent`s and renders `&App`.
- Cross-crate changes land in `fluxer-proto` (types + fixture) first, as their own task.
- Later sub-projects add `fluxer-media` (LiveKit, capture, encode) beside these; its place
  in the dependency graph is `fluxer-core` → effects → runtime → `fluxer-media`, never
  `fluxer-ui` → `fluxer-media`.

## 3. Protocol layer

### 3.1 Source of truth

The fork generates an OpenAPI document from the API's schemas (`packages/openapi`,
`pnpm generate`); the document is not committed in the fork. A job in the fork's Forgejo CI
(or `tools/` script run on demand) publishes `openapi.json` as a release asset tagged with
the fork commit. `xtask vendor-spec <fork-commit>` downloads it into
`crates/fluxer-proto/spec/openapi.json` and records the commit in
`crates/fluxer-proto/spec/SOURCE`.

A build script in `fluxer-proto` generates Rust request/response types from the spec
(`progenitor`-style codegen, or `typify` for schemas + hand-written endpoint table if
`progenitor` cannot consume the document; the plan decides after a one-task spike).
Generated code is committed (so `cargo build` needs no network and diffs are reviewable).

Upgrading the fork = re-vendor one file and fix what the compiler reports.

### 3.2 `fluxer-proto`

- Generated REST types as above.
- Hand-written gateway envelope `{op, d, s, t}` and a `GatewayEvent` enum over every
  dispatch type the Electron client handles (`fluxer_app/src/features/gateway` is the
  reference). Unknown dispatch types deserialize to `GatewayEvent::Unknown { name, payload }`.
  Unknown fields are ignored everywhere.
- Opcodes and close codes copied from `packages/constants/src/GatewayConstants.ts`
  (DISPATCH 0 … REQUEST_FORUM_UNREADS 28; close codes 4000–4012); identify flags
  (`DEBOUNCE_MESSAGE_REACTIONS`, `CHANNEL_THREADS`, `GUILD_VISITS`).
- `Snowflake(u64)` newtype parsed from strings; permission bitfields as typed `bitflags`
  including the fork's USE_SOUNDBOARD (1<<42) and USE_EXTERNAL_SOUNDS (1<<45).
- Tests: round-trip every fixture; property tests for snowflakes/timestamps/bitfields;
  tolerance tests for unknown events and fields.

### 3.3 `fluxer-api`

`reqwest` with `rustls`, typed endpoints over the generated types, one `Client` holding the
instance base URL and auth token. Handles `429` with `Retry-After`, auth errors as a typed
`Unauthorized` the core turns into re-login, and multipart uploads (interface only in
Foundation; used by sub-project 4). Tested with `wiremock`.

### 3.4 `fluxer-gateway`

Owns the connection lifecycle and nothing else:
HELLO → IDENTIFY (same identify payload and flags as the Electron client; URL query
`v=<api version>&encoding=json&compress=zstd-stream&stream=1`, i.e. a zstd streaming
frame in each direction as in `GatewayCompression.ts`, via the `zstd` crate; `compress=none`
as a fallback) → heartbeat on the HELLO interval →
RESUME with session id and sequence on drop → exponential backoff with jitter → honours
close codes (4004 authentication failed → surface re-auth, no retry; 4007/4009 → fresh
IDENTIFY). API: `connect(config) -> Connection`, `Connection::next_event()`,
`Connection::send(op)`, `Connection::state()`. Tested against a mock WebSocket server
driving every transition; fuzz target on envelope parsing.

### 3.5 Fixtures

A dev-only capture mode (`fluxer --record <dir>`) logs gateway frames and REST exchanges of
a real session with tokens and secrets scrubbed, into `fixtures/`. `fluxer-devserver`
replays them. No test or CI job contacts the live instance.

## 4. Application state (`fluxer-core`)

Elm-style single store:

```rust
pub struct App { /* state below */ }
pub enum CoreEvent { Gateway(GatewayEvent), Api(ApiResult), User(UserAction), Timer(TimerId), EffectFailed { effect: EffectId, error: CoreError } }
pub enum Effect { Fetch(ApiRequest), SendGateway(GatewayOp), Persist(PersistOp), Notify(Notification), Schedule(TimerId, Duration), /* later: Media(...) */ }
impl App { pub fn apply(&mut self, event: CoreEvent) -> Vec<Effect>; }
```

The store never performs I/O; the runtime in `apps/fluxer` executes effects and feeds
results back as events. Idempotent fetches are retried by the runtime with backoff; sends
are never retried silently.

State domains (each a module with its own reducer and tests; `apply` dispatches):

- `session`: current user, token handle, instance URL, user settings.
- `guilds`: `HashMap<GuildId, Guild>` with channels, roles, loaded members.
- `channels`: messages as an ordered map keyed by message id with loaded-range markers for
  pagination; typing indicators.
- `dms`.
- `presence`.
- `read_state`: unread and mention counts.
- `voice`: channel occupancy and own voice state (LiveKit session arrives in sub-project 2).
- `ui`: selected guild/channel, draft text per channel, settings navigation.

Derived data (unread per guild, sorted member lists) is computed by selector functions, not
stored twice.

Persistence: token in the OS keyring (`keyring`: Secret Service on Linux, Credential
Manager on Windows); settings as TOML in the platform config dir (`directories`); bounded
SQLite message cache (`rusqlite`, bundled) for instant open and offline reading. The cache
is disposable; the server is authoritative.

Errors: server data never panics the client. Failed effects become
`CoreEvent::EffectFailed`, reduced into UI state (banner with retry).

Tests: replay fixture event logs and assert state and emitted effects; invariant checks
after every event in tests (no message without its channel, counts consistent, loaded
ranges contiguous).

## 5. UI shell (`fluxer-ui`)

### 5.1 Structure

An iced application whose `Message` wraps `CoreEvent` plus purely visual messages (scroll,
hover, resize). `update` forwards core events to `App::apply` and runs effects as iced
`Task`s via the runtime; `view` is a pure function of `&App` and local view state.

Screens as modules, each with its own `Message` sub-enum, `update` and `view`:

- `login`: instance URL (prefilled), credentials, 2FA step, error display; uses the fork's
  auth endpoints.
- `main`: guild rail (72 px) · channel list (240 px) · message view · member list toggle;
  dimensions and paddings copied from the web app's CSS modules.
- `settings`: full tab/section skeleton generated from the parity list, with "coming in
  sub-project N" placeholders where a panel is not yet implemented. Foundation implements
  the panels its own features need (account basics, appearance: theme placeholder,
  notifications basics, companion apps toggle/URL/token).

### 5.2 Widgets (`fluxer-ui/src/widgets/`, each with a screenshot test)

- `message_list`: virtualised vertical list; stable scroll on prepend; "jump to present";
  day separators and grouped consecutive messages like the original.
- `rich_text`: renders the Markdown AST from the fork's Rust `markdown_parser` (linked
  natively; same parser as server and web app) into iced rich text spans: bold, italic,
  strikethrough, inline code, code blocks (with the fork's inline-Markdown highlighting
  rule carried over), links, mentions, spoilers (as placeholders if iced lacks the
  interaction in Foundation). Images, embeds and custom emoji in sub-project 4.
- `avatar`: async image load with memory + disk cache (`image`, WebP via `libfluxwebp`),
  rounded clip, presence dot.
- `badge`, `tooltip`, `context_menu`: matching the original's visuals.

### 5.3 Theme and look

`xtask gen-theme` reads the web app's CSS variables and generates `fluxer-ui/src/theme/tokens.rs`
(colours, radii, spacing, font sizes) — no hand-picked colours. Fonts: Inter bundled,
system fallback for emoji. Icons: the web app's SVG set rendered with `resvg` at the sizes
used. Keyboard shortcuts and context menus mirror the original.

Acceptance of every screen is a side-by-side screenshot against the Electron app, attached
to the PR. Known divergences (e.g. cross-message text selection) are listed in §10.

### 5.4 Platform surface in Foundation

Window state persistence; native notifications for mentions (fork `linux-notifications`
crate on Linux, `notify-rust`/WinRT toast on Windows). Tray, autostart and shortcuts are
sub-project 6.

### 5.5 UI tests

`fluxer-ui` compiles headless. Widget and screen tests render to an offscreen `wgpu`
surface (lavapipe/software Vulkan on CI) and compare PNGs with a tolerance against
`fixtures/golden/`. Behaviour is tested in `fluxer-core`; UI tests stay few and visual.

## 6. Companion status API (skeleton)

`apps/fluxer` runs the loopback status server from Foundation so the port and protocol
exist before voice does: 127.0.0.1:21863, token required, web origins refused, WebSocket
push at `/status` plus one-shot GET, 15 s heartbeat, slow readers dropped. Payload in
Foundation is `{ "voice": null }` plus the existing envelope fields; sub-project 2 fills it.
Settings → Companion apps provides toggle, URL/token copy and token regeneration, as in
the Electron fork.

## 7. Agent workflow and repo conventions

- `CLAUDE.md`: build/test (`cargo xtask ci` runs exactly what CI runs), crate ownership
  rules and invariants (§2), commit/PR conventions (same attribution lines Charles uses:
  commits end with `Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>`, PR bodies
  with `🤖 Generated with [Claude Code](https://claude.com/claude-code)`), the rule that
  protocol changes start in `fluxer-proto` with a fixture, and how to run against
  `fluxer-devserver`.
- Every crate has a `README.md` answering: what it does, how to use it, what it depends on.
- Work unit = one plan task = one crate-scoped branch in its own git worktree; tasks that
  must touch two crates are serialised and say so. Done = `cargo xtask ci` green locally and
  on both runners.
- Interfaces first: cross-crate features start with a task that lands types/traits with
  stubs and tests; dependent tasks then run in parallel.
- Independent reviewer agent per task PR, reading the diff cold against acceptance criteria
  and the parity list. Merges to `main` are triggered by Charles.
- Forgejo issues are the system of record (Charles, 2026-11-11): one issue per plan task
  (label `task`, milestone per sub-project), bugs found along the way as `bug` issues, deferred
  review findings as `follow-up` issues linked from the PR, questions for Charles as `question`.
  Branches, commits and PRs reference the issue; `Closes #n` in the PR body. `tools/fj.sh`
  wraps the API with the token from `~/.git-credentials` and never prints it.
- Fixtures over live servers (§3.5). No credentials in CI.
- Dependency hygiene: `cargo deny` (licences, advisories, bans), `cargo-machete`, MSRV in
  `rust-toolchain.toml`, committed lockfile; new dependencies only via a task that names them.

## 8. Build, CI and distribution

- Toolchain: pinned stable; `rustfmt.toml`, `clippy.toml` committed; `xtask` for all repo
  tasks so commands are identical on both OSes.
- `.forgejo/workflows/ci.yaml` on push and PR:
  - Linux job on runner `eqemu-build` in a pinned container (Ubuntu 22.04 base for glibc
    compatibility; Wayland/X11/Vulkan headers, PipeWire, ALSA/PulseAudio dev packages,
    lavapipe for offscreen tests): `cargo xtask ci` = fmt check, clippy `-D warnings`,
    `cargo deny`, tests, screenshot tests; then release build and AppImage packaging.
  - Windows job on runner `windows`: `cargo xtask ci` with MSVC; produces the portable exe.
  - Bounded build cache (`sccache` or target-dir cache) on the runners.
- `.forgejo/workflows/release.yaml` (`workflow_dispatch`): tag `native-YYYY.MMDD.N`,
  uploads AppImage, Windows exe and `SHA256SUMS` as a Forgejo release. No auto-update feed
  in Foundation (sub-project 6).
- Configuration: default instance `https://fluxer.forked.io` (build-time constant,
  overridable in the login screen and via `FLUXER_INSTANCE`); `FLUXER_LOG`; logs in the
  platform log dir with rotation; `--devserver` runs against fixtures; `--record <dir>`
  captures fixtures; `--debug-info` prints versions, GPU, backend.
- Diagnostics: `tracing` throughout; panic hook writes a report to the log dir.

## 9. Acceptance criteria for Foundation

1. Log in to `fluxer.forked.io` with password and 2FA; token persists in the keyring;
   relaunch opens the main screen directly.
2. Guild rail, channel list and message view match the Electron app side by side (dark
   theme, dimensions, fonts); screenshots in the PR.
3. Messages, edits, deletes and typing indicators from other clients appear within one
   gateway round-trip; unread and mention badges update.
4. Scroll back through 5,000+ messages without jank; jump to present works.
5. Plain-text sending works; Markdown renders on arrival with the native parser; failures
   show a retry banner, never silent loss.
6. Mentions trigger native notifications on both OSes.
7. Gateway drop → automatic resume with no visible state loss; 4004 → login screen with
   explanation.
8. Settings skeleton shows every tab/section from the parity list with placeholders.
9. Status API answers on 127.0.0.1:21863 with the Foundation payload; Companion apps
   settings work.
10. CI green on Linux and Windows; AppImage and Windows exe published as a Forgejo release;
    cold start under 1 s on the reference workstation.

## 10. Known divergences to decide explicitly

- Cross-message text selection and drag-select: iced has per-widget selection; a unified
  selection layer is a later task if required.
- Spoiler reveal, hover cards and tooltips may use simplified interactions in Foundation.
- IME behaviour differs by toolkit; verified on both OSes before Foundation is accepted.

## 11. Open items for the implementation plan

- Codegen choice for the OpenAPI document (`progenitor` vs `typify` + endpoint table): a
  one-task spike at the start of the plan.
- Exact publication mechanism for `openapi.json` from the fork's CI.
- Whether the status API needs write operations for the MiraboxMixer bridge (affects
  sub-project 2/6; recorded here so it is not forgotten).
