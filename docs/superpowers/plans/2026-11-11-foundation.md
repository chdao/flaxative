# Fluxer Native Foundation Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A native Rust client that logs in to `fluxer.forked.io`, shows guilds/channels, reads messages live and sends plain text, with the settings skeleton, parity list, status-API stub, CI on Linux + Windows and release artifacts — sub-project 1 of the program.

**Architecture:** Cargo workspace of small crates: `fluxer-proto` (pure types), `fluxer-api` (REST), `fluxer-gateway` (WebSocket lifecycle), `fluxer-core` (Elm-style store: `App::apply(CoreEvent) -> Vec<Effect>`, no I/O), `fluxer-ui` (iced views, no I/O), `fluxer-platform` (OS adapters), `fluxer-status-api`, `fluxer-devserver` (fixture server), `xtask`, and the `fluxer` binary that runs effects. The UI only ever sees `&App` and emits `CoreEvent`s.

**Tech Stack:** Rust 1.98.1 (edition 2024), iced (latest stable on crates.io at execution; record in Cargo.lock) + wgpu + winit, tokio, reqwest (rustls), tokio-tungstenite, zstd, serde/serde_json, bitflags, time, rusqlite (bundled), keyring, directories, tracing, axum (devserver), wiremock, insta, proptest, fork crates by git rev: `fluxer_markdown_parser`, `libfluxwebp`, `fluxer_linux_notifications`.

**Spec:** `docs/superpowers/specs/2026-11-11-fluxer-native-foundation-design.md` (program context: `2026-11-11-fluxer-native-program-overview.md`). Protocol facts below were read from the fork at `~/src/fluxer-soundboard` (paths given as `fork:`).

## Global Constraints

- Toolchain pinned to `1.98.1` in `rust-toolchain.toml` (matches the fork's CI; the fork's crates use edition 2024). Install locally with `rustup toolchain install 1.98.1`.
- `fluxer-core` must not depend on `iced`, `wgpu`, `winit`, `reqwest`, `tokio-tungstenite` (enforced by `deny.toml` bans scoped to that crate's dependency tree in `xtask ci`).
- `fluxer-ui` performs no I/O.
- Server data never panics the client: every deserialization tolerates unknown fields (`serde` default) and unknown enum values map to an `Unknown` variant.
- Instance default `https://fluxer.forked.io`; API base `{instance}/api/v1`; discovery `GET {instance}/api/.well-known/fluxer`.
- Auth header: `Authorization: <raw token>` (no prefix; tokens look like `flx_[A-Za-z0-9]{36}`). Also send `X-Fluxer-Features: view_channel_members_permission,channel_threads`, `X-Fluxer-Capabilities: guild_visits`, `X-Fluxer-Client-Installation-ID: <uuid v4 persisted in settings>`.
- Gateway query: `v=1&encoding=json&compress=zstd-stream&stream=1` (fallback `compress=none`); HELLO `heartbeat_interval` is 41250 ms; IDENTIFY `flags` = 14.
- Status API: `127.0.0.1:21863`, path `/status`, token in query `?token=`.
- Layout tokens (dark theme): guild rail 72 px, sidebar default 320 px (resizable 200–480), header 56 px, member list 264 px, message avatar 40 px, message gutter 12 px, line height 22 px. Fonts: "Fluxer Sans" from `fork:packages/fonts/files/FluxerSans`, "Fluxer Mono".
- Commit messages end with `Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>`; PR bodies end with `🤖 Generated with [Claude Code](https://claude.com/claude-code)`. Never commit tokens; fixtures are scrubbed.
- Every task: `cargo xtask ci` green locally before the PR; green on both runners before merge; Charles merges.
- Every task is a Forgejo issue on `charles/fluxer-native` (label `task`, milestone `Foundation`), created in Task 1 Step 7 for Tasks 2–26. Branch `task/N-<slug>`, commits `Refs #<issue>`, PR title `Task N: <name> (#<issue>)`, PR body `Closes #<issue>`. Bugs found but not fixed → `bug` issue; deferred review findings → `follow-up` issue linked from the PR; questions for Charles → `question` issue. Use `tools/fj.sh`; never print the token.

## Review Focus

1. Gateway frames with `t` values the client does not model (there are 84; Foundation models ~25) must flow through as `GatewayEvent::Unknown` and never disconnect or panic — test in Task 4.
2. A `MESSAGE_CREATE` for a channel the client has never loaded (unknown channel id) must be stored/ignored without panicking and must not create phantom unread state — test in Task 10.
3. Login against an instance with captcha enabled returns a captcha error; the client must show a clear message, not a generic failure or a hang — test in Task 6 and Task 17.
4. zstd stream decode failure mid-session must reconnect with `compress=none`, not loop forever — test in Task 7.
5. The SQLite cache being corrupt or from an older schema must be discarded and rebuilt, never block startup — test in Task 12.

## Parallelism map

- Phase 0: Task 1 alone.
- Phase 1 (after 1): Tasks 2 → {3, 4} in parallel; 5 after 3; 6 after 3; 7 after 4.
- Phase 2 (after 3, 4): Task 8 → {9, 10, 11} in parallel → 12.
- Phase 3 (after 6, 7, 12): Tasks 13, 14, 15 in parallel (15 only needs Task 1).
- Phase 4 (after 8; 16 needs only Task 1): 16 → {17, 18, 19, 21} in parallel → 20 (needs 19, 21) → 22, 23 in parallel → 24.
- Phase 5 (after all): 25 → 26.

---

## Phase 0 — Workspace

### Task 1: Workspace scaffold, xtask ci, CI workflows

**Issue:** #1

**Files:**
- Create: `Cargo.toml` (workspace), `rust-toolchain.toml`, `rustfmt.toml`, `clippy.toml`, `deny.toml`, `.gitignore`
- Create: `crates/{fluxer-proto,fluxer-api,fluxer-gateway,fluxer-core,fluxer-ui,fluxer-platform,fluxer-status-api,fluxer-devserver,xtask}/Cargo.toml` + `src/lib.rs` (empty `//!` doc) + `README.md` (what / how to use / depends on, one paragraph each)
- Create: `apps/fluxer/Cargo.toml`, `apps/fluxer/src/main.rs` (prints version)
- Create: `xtask/src/main.rs`, `.cargo/config.toml` (`[alias] xtask = "run -q -p xtask --"`)
- Create: `.forgejo/workflows/ci.yaml`
- Test: `xtask/tests/ci_smoke.rs`

**Interfaces:**
- Produces: `cargo xtask ci` (fmt check → clippy `--all-targets -D warnings` → `cargo deny check` → `cargo test --workspace` → screenshot tests when `FLUXER_SCREENSHOT_TESTS=1`), `cargo xtask <sub>` dispatch for later tasks (`gen-theme`, `vendor-spec`, `spec-check`, `extract-parity`, `parity-check`, `package`) returning "not implemented" exit 2 until implemented.

- [ ] **Step 1: Write failing test** `xtask/tests/ci_smoke.rs::ci_passes_on_empty_workspace` — runs `cargo run -p xtask -- ci` via `std::process::Command` from the workspace root, asserts exit status success.
- [ ] **Step 2: Run** `cargo test -p xtask` → FAIL (no `ci` subcommand).
- [ ] **Step 3: Implement** `xtask/src/main.rs` with `fn main() -> ExitCode`, `enum Cmd { Ci, GenTheme, VendorSpec, SpecCheck, ExtractParity, ParityCheck, Package }` parsed with `clap`; `fn run_ci() -> anyhow::Result<()>` executing the command sequence above and failing on first error. Workspace `Cargo.toml` with `[workspace] resolver = "3"`, `members = ["crates/*", "apps/*", "xtask"]`, shared `[workspace.dependencies]` for serde, serde_json, tokio, anyhow, thiserror, tracing. `deny.toml`: licenses allow MIT/Apache-2.0/BSD-*/ISC/Zlib/MPL-2.0/Unicode-3.0; advisories deny; bans: `iced`, `wgpu`, `winit`, `reqwest`, `tokio-tungstenite` wrapped as `wrappers`-free bans checked by an extra xtask step `cargo tree -p fluxer-core -e normal` grep (fail if any appears).
- [ ] **Step 4: Run** `cargo test -p xtask` → PASS; `cargo xtask ci` → exit 0.
- [ ] **Step 5: Write** `.forgejo/workflows/ci.yaml`: `on: [push, pull_request]`; job `linux` `runs-on: eqemu-build`, `container: image: ubuntu:22.04`, steps: apt `build-essential pkg-config curl git libssl-dev libdbus-1-dev libwayland-dev libxkbcommon-dev libvulkan-dev mesa-vulkan-drivers libasound2-dev libpipewire-0.3-dev libfontconfig1-dev`; install rustup 1.98.1 (copy the pattern in `fork:.forgejo/scripts/build-linux.sh:63-68`); cache `~/.cargo/registry` + `target` keyed on `Cargo.lock`; `cargo xtask ci` with `FLUXER_SCREENSHOT_TESTS=1`. Job `windows` `runs-on: windows`: rustup install as in `fork:.forgejo/workflows/build-desktop.yaml:255-261` with 1.98.1; `cargo xtask ci`.
- [ ] **Step 6: Commit** `chore: workspace scaffold, xtask ci and Forgejo CI`.
- [ ] **Step 7: Issue tracker setup.** Create `tools/fj.sh` (bash: `fj.sh <METHOD> <api-path> [json-body]` → `curl -fsS` to `https://git.forked.io/api/v1/...` with `Authorization: token $(…)` read from `~/.git-credentials` into a variable, never echoed; `set -u`, no `set -x`). With it: create labels `task`, `bug`, `follow-up`, `question`, `ci`, `parity`, `good-first-task`; milestone `Foundation`; one issue per Task 1–26 titled `Task N: <name>` whose body is that task's **Files** and **Interfaces** blocks plus a link to this plan; write the resulting issue numbers into a `**Issue:** #n` line under each task heading in this file. Test: `tools/fj.sh GET /repos/charles/fluxer-native/issues?labels=task&state=open&limit=50 | jq length` prints `26` (Task 1 has an issue too, so its own commits and PR can reference it).
- [ ] **Step 8: Commit** `chore: Forgejo issue helper, labels, milestone and task issues`.

---

## Phase 1 — Protocol

### Task 2: `fluxer-proto` primitives

**Issue:** #2

**Files:**
- Create: `crates/fluxer-proto/src/{lib.rs,snowflake.rs,timestamp.rs,permissions.rs,enums.rs}`
- Test: `crates/fluxer-proto/tests/primitives.rs`

**Interfaces:**
- Produces: `Snowflake(pub u64)` (serde as decimal string; `FromStr`, `Display`; `fn timestamp(&self) -> Timestamp` using `FLUXER_EPOCH = 1_420_070_400_000` ms, 22-bit shift), `Timestamp` (RFC 3339 via `time`), `bitflags! Permissions: u64` copied verbatim from `fork:packages/constants/src/ChannelConstants.ts:172-220` (incl. `VIEW_CHANNEL = 1<<10`, `USE_SOUNDBOARD = 1<<42`, `USE_EXTERNAL_SOUNDS = 1<<45`, `VIEW_CHANNEL_MEMBERS = 1<<54`) serialized as decimal string; `ChannelType` (0,1,2,3,4,5,10,11,12,15,16,998,999 + `Unknown(u16)`), `MessageType` (0–7,12,18,19,21,99 + `Unknown(u16)`), `UserStatus` (`online|idle|dnd|offline|invisible` + `Unknown(String)` keeping the raw value; `Clone`, not `Copy`; match as `UserStatus::Unknown(_)`).

- [ ] **Step 1: Write failing tests**: `snowflake_roundtrips_as_string` (`"1554245914976059392"` ↔ u64), `snowflake_timestamp_uses_fluxer_epoch`, `permissions_parse_decimal_string_bitfield` (`"1024"` has `VIEW_CHANNEL`), `channel_type_unknown_value_preserved` (`777` → `Unknown(777)` and back), proptest `snowflake_string_roundtrip`.
- [ ] **Step 2: Run** `cargo test -p fluxer-proto` → FAIL.
- [ ] **Step 3: Implement** the types above; enums via `serde_repr`-style manual `Deserialize` from `u16` with the `Unknown` fallback.
- [ ] **Step 4: Run** → PASS. **Step 5: Commit** `feat(proto): snowflake, timestamp, permissions and wire enums`.

### Task 3: `fluxer-proto` REST wire models + hand-authored fixtures

**Issue:** #3

**Files:**
- Create: `crates/fluxer-proto/src/models/{mod.rs,user.rs,guild.rs,channel.rs,message.rs,read_state.rs,presence.rs,settings.rs,instance.rs,auth.rs}`
- Create: `fixtures/rest/{well_known.json,login_ok.json,login_mfa.json,user_me.json,guild.json,channel_text.json,channel_voice.json,channel_dm.json,member.json,role.json,message_default.json,message_reply.json,messages_page.json}` — authored by hand from the TS schemas, realistic values, no secrets
- Test: `crates/fluxer-proto/tests/models_roundtrip.rs`

**Interfaces:**
- Produces (all `#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]`, `#[serde(default)]` on optional fields):
  - `UserPartial { id: Snowflake, username, discriminator: String, global_name: Option<String>, avatar: Option<String>, avatar_color: Option<u32>, bot: bool, system: bool, flags: u64 }`; `UserPrivate` = `UserPartial` fields + `email: Option<String>, verified: bool, mfa_enabled: bool` (`fork:packages/schema/src/domains/user/UserResponseSchemas.ts:524-587`).
  - `Guild` (`GuildResponseSchemas.ts:264-306`): `id, name, icon: Option<String>, banner, owner_id, system_channel_id, features: Vec<String>, member_count: Option<u64>, online_count, joined_at, unavailable: bool, roles: Vec<Role>, channels: Vec<Channel>, emojis: Vec<Value>`.
  - `Role` (`GuildRoleSchemas.ts:7-18`), `Channel` (`ChannelSchemas.ts:152-178`: `id, guild_id, name, topic, r#type: ChannelType, position, parent_id, last_message_id, last_pin_timestamp, permission_overwrites: Vec<PermissionOverwrite{id, kind: u8 as "type", allow: Permissions, deny: Permissions}>, recipients: Vec<UserPartial>, nsfw, rate_limit_per_user, owner_id, icon`), `GuildMember` (`GuildMemberSchemas.ts:52-65`).
  - `Message` (`MessageResponseSchemas.ts:122-176`: `id, channel_id, author: UserPartial, r#type: MessageType, flags: u64, content: String, timestamp: Timestamp, edited_timestamp: Option<Timestamp>, pinned, mention_everyone, tts, mentions: Vec<UserPartial>, mention_roles: Vec<Snowflake>, attachments: Vec<Value>, embeds: Vec<Value>, reactions: Vec<Value>, message_reference: Option<MessageReference>, referenced_message: Option<Option<Box<Message>>> (double option: absent vs null), nonce: Option<String>`).
  - `ReadState { id: Snowflake, mention_count: u32, last_message_id: Option<Snowflake>, last_pin_timestamp, version }`, `Presence { guild_id, user: UserPartial, status: UserStatus, afk, mobile, custom_status: Option<Value> }`.
  - `UserSettings` = `serde_json::Value` newtype with typed accessors `guild_positions() -> Vec<Snowflake>`, `theme() -> Option<String>` (full typing is sub-project 7).
  - `WellKnown { api_code_version: String, endpoints: Endpoints { api, api_client, api_public, gateway, media, static_cdn, webapp: String, upload_relay: Option<String> } }`.
  - `LoginRequest { login: String, password: String }`, `LoginResponse` = untagged enum `Ok(AuthToken { token, user_id, user: UserPartial })` | `Mfa { mfa: bool(true), ticket, allowed_methods: Vec<String>, totp: bool, webauthn: bool, backup_codes: bool }`; `MfaTotpRequest { code, ticket }`; `MessagesQuery { limit: u8, before/after/around: Option<Snowflake> }`; `SendMessageRequest { content: String, nonce: String }`; `EditMessageRequest { content }`.

- [ ] **Step 1: Write failing test** `every_rest_fixture_roundtrips`: for each fixture → deserialize to its model → serialize → `serde_json::Value` structural equality with the fixture (fields the model drops are allowed only if listed in an explicit `IGNORED_FIELDS` map; keep that map small). Plus `message_referenced_message_absent_vs_null` and `unknown_fields_are_ignored`.
- [ ] **Step 2: Run** → FAIL. **Step 3: Implement** models and author fixtures. **Step 4: Run** → PASS.
- [ ] **Step 5: Commit** `feat(proto): REST wire models and fixtures`.

### Task 4: `fluxer-proto` gateway envelope, opcodes, events

**Issue:** #4

**Files:**
- Create: `crates/fluxer-proto/src/gateway/{mod.rs,envelope.rs,opcodes.rs,events.rs,identify.rs,ready.rs}`
- Create: `fixtures/gateway/{hello.json,ready.json,message_create.json,message_update.json,message_delete.json,typing_start.json,presence_update.json,guild_create.json,channel_update.json,unknown_event.json,invalid_session.json}`
- Test: `crates/fluxer-proto/tests/gateway.rs`

**Interfaces:**
- Produces: `Envelope { op: Opcode, d: Option<Value>, s: Option<u64>, t: Option<String> }`; `Opcode` enum with the 18 values from `fork:packages/constants/src/GatewayConstants.ts:5-24` + `Unknown(u8)`; `CloseCode` 4000–4012 + `Unknown(u16)`; `IDENTIFY_FLAGS: u32 = 14`; `ClientProperties { os, os_version, browser: "Fluxer Native", browser_version, device: "desktop", system_locale, locale, build_version, desktop_app_version, desktop_app_channel: "stable", desktop_arch, desktop_os, e2ee_capable: false }`; `Identify { token, properties, presence: Option<PresenceUpdate>, flags }`; `Resume { token, session_id, seq }`; `Hello { heartbeat_interval: u64 }`.
- `ReadyPayload` per `fork:fluxer_app/src/features/gateway/events/GatewayReady.ts:64-84`: `session_id, guilds: Vec<GuildReadyData>, user: UserPrivate, private_channels: Vec<Channel>, users: Vec<UserPartial>, user_settings: UserSettings, read_states: Vec<ReadState>, presences: Vec<Presence>, relationships: Vec<Value>, pinned_dms: Vec<Snowflake>`; `GuildReadyData { id, properties: Guild (without roles/channels), channels: Vec<Channel>, members: Vec<GuildMember>, roles: Vec<Role>, member_count, online_count, presences: Vec<Presence>, voice_states: Vec<Value>, joined_at, unavailable: bool }`.
- `GatewayEvent` enum: typed variants `Ready, Resumed, MessageCreate(Message), MessageUpdate(MessageUpdate{id, channel_id, content: Option<String>, edited_timestamp, ..}), MessageDelete{id, channel_id, guild_id}, MessageDeleteBulk{ids, channel_id}, MessageAck{channel_id, message_id, mention_count}, TypingStart{channel_id, user_id, timestamp, guild_id}, ChannelCreate(Channel), ChannelUpdate(Channel), ChannelDelete(Channel), GuildCreate(GuildReadyData), GuildUpdate(Guild), GuildDelete{id, unavailable}, GuildMemberAdd{guild_id, member}, GuildMemberUpdate{..}, GuildMemberRemove{guild_id, user}, GuildRoleCreate/Update/Delete, PresenceUpdate(Presence), UserUpdate(UserPrivate), UserSettingsUpdate(UserSettings), ReadStateUpdate` and `Unknown { name: String, payload: Value }`. `fn GatewayEvent::from_dispatch(t: &str, d: Value) -> Result<GatewayEvent, ProtoError>` — unknown `t` → `Unknown`; known `t` with malformed `d` → `Err(ProtoError::Malformed{t, source})` (caller logs and continues). `const DISPATCH_NAMES: [&str; 84]` listing every name from `fork:fluxer_app/src/features/gateway/events/EventRouter.ts:109-196` (kept for the parity test).

- [ ] **Step 1: Write failing tests**: `envelope_roundtrip`, `hello_parses_41250`, `ready_fixture_parses_with_guild_properties_nested`, `unknown_dispatch_becomes_unknown_variant` (uses `unknown_event.json` with `t: "FAVORITE_MEME_CREATE"`), `malformed_known_dispatch_is_error_not_panic`, `identify_serializes_flags_14`, `all_84_dispatch_names_are_classified` (every name either maps to a typed variant or is in an explicit `UNTYPED_IN_FOUNDATION` list — the test fails if the two sets don't cover all 84).
- [ ] **Step 2: Run** → FAIL. **Step 3: Implement.** **Step 4: Run** → PASS.
- [ ] **Step 5: Commit** `feat(proto): gateway envelope, opcodes and events`.

### Task 5: OpenAPI vendoring and contract check (spike with decision)

**Issue:** #5

**Files:**
- Create: `xtask/src/vendor_spec.rs`, `xtask/src/spec_check.rs`, `crates/fluxer-proto/spec/{openapi.json,SOURCE}`
- Test: `crates/fluxer-proto/tests/spec_contract.rs`

**Interfaces:**
- Produces: `cargo xtask vendor-spec --from <path-or-url>` copies the fork's generated `fluxer_api/src/api/openapi/openapi.json` (OpenAPI 3.1.0, ~1.85 MB; produced in the fork with `pnpm openapi:generate`, also served at `{instance}/api/openapi.json`) and writes `SOURCE` (`fork commit <sha>` or `url <url> <date>`). `cargo xtask spec-check` runs the contract test.

- [ ] **Step 1: Spike (time-box: one task)** — try `typify` on the vendored document's `components.schemas`. Decision rule: adopt generated types **only if** it compiles for `UserPartial`, `Guild`, `Channel`, `Message` without manual patches; otherwise keep the hand-written models from Task 3 and rely on the contract test below. Record the decision and reason in `crates/fluxer-proto/README.md`.
- [ ] **Step 2: Write failing test** `hand_written_models_match_spec_schemas`: for the map `{UserPartial→"UserPartialResponse", Guild→"GuildResponse", Channel→"ChannelResponse", Message→"MessageResponse", Role→"GuildRoleResponse", GuildMember→"GuildMemberResponse"}` assert every `required` property of the schema is a non-`Option` serde field on the model, and every model field name exists in the schema's `properties` (schema names verified against the vendored file when writing the test; adjust names if they differ).
- [ ] **Step 3: Run** → FAIL (no spec vendored). **Step 4: Implement** `vendor-spec` (reqwest blocking or fs copy) and vendor the spec from the local fork checkout (`~/src/fluxer-soundboard`, run its generator if the file is absent). **Step 5: Run** → PASS; fix model mismatches the test reveals.
- [ ] **Step 6: Commit** `feat(proto): vendor OpenAPI spec and contract-check models`.

### Task 6: `fluxer-api` REST client

**Issue:** #6

**Files:**
- Create: `crates/fluxer-api/src/{lib.rs,client.rs,error.rs,auth.rs,instance.rs,messages.rs,users.rs,ratelimit.rs}`
- Test: `crates/fluxer-api/tests/{auth.rs,messages.rs,ratelimit.rs}` (wiremock)

**Interfaces:**
- Produces: `ApiClient::new(instance: Url, installation_id: Uuid) -> ApiClient`; `fn with_token(&self, token: SecretString) -> ApiClient`; `async fn discover(&self) -> Result<WellKnown>` (`GET {instance}/api/.well-known/fluxer`); `async fn login(&self, req: &LoginRequest) -> Result<LoginResponse>` (`POST /auth/login`); `async fn login_totp(&self, &MfaTotpRequest) -> Result<AuthToken>` (`POST /auth/login/mfa/totp`); `async fn logout(&self)` (`POST /auth/logout`, 204); `async fn me(&self) -> Result<UserPrivate>` (`GET /users/@me`); `async fn messages(&self, channel: Snowflake, q: &MessagesQuery) -> Result<Vec<Message>>` (`GET /channels/{id}/messages`, newest first); `async fn send_message(&self, channel, &SendMessageRequest) -> Result<Message>`; `async fn edit_message`, `async fn delete_message` (204), `async fn typing(&self, channel)` (`POST /channels/{id}/typing`, 204 or 200 JSON ignored), `async fn ack(&self, channel, message)` (`POST /channels/{cid}/messages/{mid}/ack`).
- `ApiError` enum: `Unauthorized`, `CaptchaRequired { site_key: Option<String> }` (error body `code` matching the fork's `CaptchaRequiredError`, see `fork:fluxer_api/src/api/middleware/CaptchaMiddleware.ts:76-94`), `IpAuthorizationRequired`, `RateLimited { retry_after: Duration }`, `Http { status, code: Option<String>, message }`, `Transport(reqwest::Error)`, `Decode(serde_json::Error)`.
- Rate limiting: on 429 read `retry-after` (seconds, float) → wait once and retry idempotent GETs; non-idempotent calls surface `RateLimited`.

- [ ] **Step 1: Write failing tests** (wiremock): `login_sends_raw_token_header_on_next_call`, `login_mfa_response_parses`, `login_captcha_required_error`, `messages_query_encodes_before_and_limit`, `send_message_posts_content_and_nonce`, `get_retries_once_on_429_then_succeeds`, `post_429_surfaces_rate_limited`, `401_is_unauthorized`, `extra_fluxer_headers_present`.
- [ ] **Step 2: Run** → FAIL. **Step 3: Implement** with `reqwest` (`rustls-tls`, `json`), `secrecy::SecretString` for tokens, `Debug` impl that redacts. **Step 4: Run** → PASS.
- [ ] **Step 5: Commit** `feat(api): REST client with auth, messages and rate limiting`.

### Task 7: `fluxer-gateway` state machine and transport

**Issue:** #7

**Files:**
- Create: `crates/fluxer-gateway/src/{lib.rs,machine.rs,transport.rs,compression.rs,connection.rs}`
- Test: `crates/fluxer-gateway/tests/{machine.rs,connection.rs}`; `crates/fluxer-gateway/fuzz/fuzz_targets/envelope.rs` (cargo-fuzz, not run in CI)

**Interfaces:**
- Produces (pure): `GatewayMachine::new(token: SecretString, properties: ClientProperties) -> Self`; `enum Input { SocketOpen, Frame(Envelope), SocketClosed(Option<u16>), DecodeFailed, Tick(Instant) }`; `enum Output { Send(Envelope), Dispatch { seq: u64, event: GatewayEvent }, ScheduleTick(Duration), Reconnect { resume: bool, after: Duration, compression: Compression }, AuthFailed, StateChanged(GatewayState) }`; `fn handle(&mut self, Input) -> Vec<Output>`; `enum GatewayState { Disconnected, Connecting, Identifying, Resuming, Ready { session_id }, Reconnecting, AuthFailed }` (`AuthFailed` is terminal: the machine emits no further `Reconnect`). Rules: on HELLO schedule first heartbeat at `interval*0.8 + jitter(0..=min(1500, interval*0.05))`, then every `interval`; heartbeat `d` = last seq; missing ACK for 15 s → `Reconnect{resume: true}`; op 1 from server → immediate heartbeat; op 7 → `Reconnect{resume: true}`; op 9 `d=true` → `Reconnect{resume: true, after: 2.5–3.5 s}`, `d=false` → `Reconnect{resume: false}`; close 4004 → `AuthFailed`; 4007/4009 → fresh identify; other closes → resume with exponential backoff 1 s·2ⁿ capped 60 s, jittered; `DecodeFailed` → `Reconnect{compression: None}`; `RESUMED` dispatch → `Ready`.
- Produces (I/O): `Connection::connect(gateway_url: Url, machine: GatewayMachine) -> Result<Connection>`; `async fn next(&mut self) -> Option<ConnectionEvent>` where `enum ConnectionEvent { Dispatch(u64, GatewayEvent), State(GatewayState) }` (auth failure arrives as `State(GatewayState::AuthFailed)`); `fn send(&self, Envelope)`. Transport: `tokio-tungstenite` (rustls), zstd streaming both directions (`zstd::stream::{Encoder,Decoder}` level 3, window log ≤ 21), binary frames when compressed; URL query `v=1&encoding=json&compress=zstd-stream&stream=1`.

- [ ] **Step 1: Write failing machine tests**: `hello_schedules_identify_and_first_heartbeat_in_window`, `heartbeat_carries_last_seq`, `missing_ack_15s_reconnects_with_resume`, `close_4004_is_auth_failed`, `invalid_session_false_clears_session`, `decode_failure_reconnects_without_compression`, `reconnect_backoff_caps_at_60s`, `resumed_dispatch_returns_to_ready`; proptest `random_frames_never_panic`.
- [ ] **Step 2: Run** → FAIL. **Step 3: Implement** `machine.rs`. **Step 4: Run** → PASS. **Step 5: Commit** `feat(gateway): connection state machine`.
- [ ] **Step 6: Write failing connection tests** with an in-process `tokio-tungstenite` server: `identify_sent_after_hello_with_compression`, `dispatch_events_are_yielded_in_order`, `server_close_triggers_reconnect_with_resume_payload`, `zstd_roundtrip_both_directions`.
- [ ] **Step 7: Run** → FAIL. **Step 8: Implement** `transport.rs`, `compression.rs`, `connection.rs` (a tokio task driving the machine; timers via `tokio::time`). **Step 9: Run** → PASS.
- [ ] **Step 10: Commit** `feat(gateway): websocket transport with zstd streaming`.

---

## Phase 2 — Core

### Task 8: `fluxer-core` store skeleton and session domain

**Issue:** #8

**Files:**
- Create: `crates/fluxer-core/src/{lib.rs,app.rs,event.rs,effect.rs,ids.rs,session.rs,error.rs}`
- Test: `crates/fluxer-core/tests/session.rs`

**Interfaces:**
- Produces: `pub struct App { pub session: Session, pub guilds: Guilds, pub channels: Channels, pub messages: Messages, pub presence: PresenceState, pub read_state: ReadStates, pub ui: UiState, next_effect_id: u64 }` (domains stubbed as empty structs until their tasks); `fn App::new(config: CoreConfig) -> App`; `fn apply(&mut self, event: CoreEvent) -> Vec<Effect>`.
- `enum CoreEvent { Gateway(GatewayEvent), GatewayState(GatewayState), Api(ApiResult), User(UserAction), Timer(TimerId), EffectFailed { id: EffectId, error: CoreError }, Persisted(PersistResult) }`.
- `enum Effect { Api { id: EffectId, req: ApiRequest }, ConnectGateway { url: Url, token: SecretString }, DisconnectGateway, SendGateway(Envelope), Persist(PersistOp), Notify(Notification), Schedule { id: TimerId, after: Duration }, OpenUrl(Url) }`.
- `enum AuthError { InvalidCredentials, CaptchaRequired, IpAuthorizationRequired, Network(String), SessionExpired, Other(String) }` (mapped from `ApiError` in the session reducer; the UI renders the strings in Task 17).
- `enum ApiRequest { Discover, Login { login, password }, LoginTotp { ticket, code }, Logout, Me, FetchMessages { channel_id, before: Option<Snowflake>, limit: u8 }, SendMessage { channel_id, content, nonce }, EditMessage {..}, DeleteMessage {..}, Typing { channel_id }, Ack { channel_id, message_id } }`; `enum ApiResult { Discover(WellKnown), Login(LoginResponse), LoginTotp(AuthToken), LoggedOut, Me(UserPrivate), Messages { channel_id, before, items: Vec<Message> }, Sent { nonce, message: Message }, Edited(Message), Deleted { channel_id, message_id }, TypingOk, AckOk }`.
- `enum UserAction { SetInstance(Url), SubmitLogin { login, password }, SubmitTotp { code }, Logout, SelectGuild(Option<Snowflake>), SelectChannel(Snowflake), ScrolledToOldest(Snowflake), DraftChanged { channel_id, text }, SendDraft(Snowflake), RetrySend { nonce: String }, MarkRead(Snowflake), ToggleMemberList, SidebarResized(u16), WindowFocus(bool), OpenSettings(Option<SettingsTab>), CloseSettings, OpenUrl(Url), RegenerateStatusToken, SetStatusApiEnabled(bool), SetNotificationsEnabled(bool) }`.
- `Session` states: `enum Auth { LoggedOut { error: Option<AuthError> }, Discovering, LoggingIn, AwaitingTotp { ticket }, LoggedIn { token, user: UserPrivate, endpoints: Endpoints } }`. Flow: `SubmitLogin` → `Api Discover` (if endpoints unknown) then `Api Login` → `Ok` ⇒ `Persist(SaveToken)` + `ConnectGateway` ; `Mfa` ⇒ `AwaitingTotp`; `ApiError::Unauthorized` on any call while logged in ⇒ `LoggedOut{error: SessionExpired}` + `DisconnectGateway` + `Persist(ClearToken)`; `GatewayState::AuthFailed` likewise.

- [ ] **Step 1: Write failing tests**: `login_happy_path_emits_discover_login_persist_connect`, `login_mfa_moves_to_awaiting_totp_then_connects`, `captcha_error_shows_message_and_stays_logged_out`, `unauthorized_while_logged_in_logs_out_and_disconnects`, `effects_get_unique_ids`.
- [ ] **Step 2: Run** → FAIL. **Step 3: Implement.** **Step 4: Run** → PASS. **Step 5: Commit** `feat(core): store skeleton and session reducer`.

### Task 9: Guilds and channels domain

**Issue:** #9

**Files:**
- Create: `crates/fluxer-core/src/{guilds.rs,channels.rs,selectors/mod.rs,selectors/sidebar.rs}`
- Test: `crates/fluxer-core/tests/guilds_channels.rs`

**Interfaces:**
- Produces: `Guilds { by_id: HashMap<Snowflake, GuildRecord> }` where `GuildRecord { guild: Guild, roles: BTreeMap<Snowflake, Role>, channels: BTreeSet<Snowflake>, members: HashMap<Snowflake, GuildMember>, member_count, unavailable }`; `Channels { by_id: HashMap<Snowflake, Channel> }` (guild channels + DMs); reducers for `Ready` (populate from `guilds[].properties/channels/roles/members`, `private_channels`), `GuildCreate/Update/Delete`, `ChannelCreate/Update/Delete`, `GuildRole*`, `GuildMember*`.
- Selectors: `fn guild_order(app: &App) -> Vec<Snowflake>` (from `user_settings.guild_positions`, unknown guilds appended by `joined_at`), `fn channel_tree(app: &App, guild: Snowflake) -> Vec<SidebarSection { category: Option<Channel>, channels: Vec<Channel> }>` sorted by `position` then id, text/announcement/forum before voice within a category, only channels where `can_view(app, channel)`; `fn can_view(app, &Channel) -> bool` computing `VIEW_CHANNEL` from `@everyone` + member roles + overwrites (role then member), owner sees all; `fn dm_list(app) -> Vec<Channel>` sorted by `last_message_id` desc.

- [ ] **Step 1: Write failing tests** using `fixtures/gateway/ready.json`: `ready_populates_guilds_channels_and_dms`, `channel_tree_groups_by_category_and_sorts`, `guild_order_follows_user_settings_then_joined_at`, `can_view_respects_role_and_member_overwrites` (4 cases), `channel_delete_removes_from_tree`, `guild_delete_unavailable_keeps_record_marked`.
- [ ] **Step 2: Run** → FAIL. **Step 3: Implement.** **Step 4: Run** → PASS. **Step 5: Commit** `feat(core): guild and channel reducers and sidebar selectors`.

### Task 10: Messages, typing, read state

**Issue:** #10

**Files:**
- Create: `crates/fluxer-core/src/{messages.rs,typing.rs,read_state.rs,selectors/messages.rs}`
- Test: `crates/fluxer-core/tests/messages.rs`

**Interfaces:**
- Produces: `Messages { by_channel: HashMap<Snowflake, ChannelMessages> }`, `ChannelMessages { items: BTreeMap<Snowflake, MessageRecord>, oldest_loaded: Option<Snowflake>, reached_start: bool, loading: Option<EffectId>, pending: Vec<PendingMessage { nonce, content, created_at }> }`; `MessageRecord { message: Message, state: Sent | Pending | Failed }`.
- Reducers: `SelectChannel` → if no items, `Api FetchMessages{limit: 50, before: None}`; `ScrolledToOldest` → fetch `before: oldest_loaded` unless `reached_start` or loading; `ApiResult::Messages` (<50 items ⇒ `reached_start`); `MessageCreate` (for unknown channel: ignore with `tracing::debug`; if `nonce` matches pending → replace), `MessageUpdate` (merge content/edited_timestamp/embeds), `MessageDelete(Bulk)`; `SendDraft` → `nonce = Snowflake-like u64 string`, push `Pending`, `Api SendMessage`; `EffectFailed` for a send → mark `Failed` (retry via `UserAction::RetrySend(nonce)`); `DraftChanged` → `Api Typing` at most every 8 s per channel.
- `TypingState`: `HashMap<Snowflake(channel), HashMap<Snowflake(user), Instant>>` expiring after 10 s via `Schedule`.
- `ReadStates`: from `ready.read_states`, `MessageAck`; `unread(app, channel) -> bool` = `channel.last_message_id > read_state.last_message_id`; `mention_count(app, channel)`; `MarkRead(channel)` → `Api Ack{last message}` + local update; `MessageCreate` in a non-selected channel increments nothing locally (server-driven `mention_count`), but sets unread via `last_message_id`.
- Selector: `fn timeline(app, channel) -> Vec<TimelineItem { DaySeparator(Date) | Message { record, grouped_with_previous: bool } }>` — grouped when same author, within 7 minutes, previous not a system message, no reply.

- [ ] **Step 1: Write failing tests**: `select_channel_fetches_first_page_once`, `scroll_to_oldest_pages_with_before`, `short_page_marks_reached_start`, `message_create_unknown_channel_is_ignored` (Review Focus 2), `pending_message_replaced_by_create_with_same_nonce`, `send_failure_marks_failed_and_retry_resends`, `typing_throttled_to_8s`, `typing_indicator_expires_after_10s`, `unread_derived_from_last_message_ids`, `ack_updates_read_state`, `timeline_groups_and_separates_days`.
- [ ] **Step 2: Run** → FAIL. **Step 3: Implement.** **Step 4: Run** → PASS. **Step 5: Commit** `feat(core): messages, typing and read state`.

### Task 11: Presence, users, UI state

**Issue:** #11

**Files:**
- Create: `crates/fluxer-core/src/{presence.rs,users.rs,ui.rs,selectors/members.rs}`
- Test: `crates/fluxer-core/tests/presence_ui.rs`

**Interfaces:**
- Produces: `Users { by_id: HashMap<Snowflake, UserPartial> }` (from ready `users`, message authors, members); `PresenceState { by_user: HashMap<Snowflake, UserStatus> }` from `presences` + `PresenceUpdate`; `UiState { selected_guild: Option<Snowflake>, selected_channel: Option<Snowflake>, last_channel_per_guild: HashMap<..>, drafts: HashMap<Snowflake, String>, member_list_open: bool, sidebar_width: u16 (default 320, clamp 200..=480), window_focused: bool (default true), settings: Option<SettingsTab> }`; selector `fn member_list(app, guild) -> Vec<MemberGroup { role: Option<Role>, members: Vec<(GuildMember, UserStatus)> }>` (hoisted roles by position, then "Online", then "Offline"); `fn display_name(app, user_id, guild: Option<Snowflake>) -> String` (nick > global_name > username).

- [ ] **Step 1: Write failing tests**: `presence_update_changes_status`, `member_list_hoists_roles_then_online_offline`, `select_guild_restores_last_channel`, `display_name_precedence`, `sidebar_width_clamped`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(core): presence, users and ui state`.

### Task 12: Persistence (`fluxer-platform::store`)

**Issue:** #12

**Files:**
- Create: `crates/fluxer-platform/src/{lib.rs,paths.rs,settings.rs,secrets.rs,cache.rs}`
- Create: `crates/fluxer-core/src/persist.rs`
- Test: `crates/fluxer-platform/tests/{settings.rs,cache.rs}`, `crates/fluxer-core/tests/persist.rs`

**Interfaces:**
- Core side: `enum PersistOp { SaveToken(SecretString), ClearToken, SaveSettings(LocalSettings), CacheMessages { channel_id, messages: Vec<Message> }, CacheReady(Box<ReadyPayload>) }`, `enum PersistResult { Loaded { token: Option<SecretString>, settings: LocalSettings, cached_ready: Option<ReadyPayload> }, Ok }`; `App::new` emits nothing; the runtime sends `CoreEvent::Persisted(Loaded{..})` first; if a token is present the session goes `Discovering` → `Me` → `ConnectGateway`, and cached ready data populates the store marked `stale: true` until the live READY replaces it.
- Platform side: `Paths::new(app_name: "fluxer-native") -> Paths { config_dir, data_dir, cache_dir, log_dir }` via `directories::ProjectDirs`; `LocalSettings` (TOML: `instance_url`, `installation_id: Uuid`, `sidebar_width`, `window: {x,y,w,h,maximized}`, `notifications_enabled: bool (default true)`, `status_api: {enabled: bool, token: String}` — token generated as 24 random bytes base64url like the Electron fork) with `load(&Paths) -> LocalSettings` (defaults on missing/invalid, invalid file renamed `.bad`) and `save`; `Secrets::save_token/load_token/clear_token` via `keyring::Entry::new("fluxer-native", &instance_host)`; `Cache::open(&Paths) -> Cache` (rusqlite bundled, `PRAGMA user_version = 1`; on open error or version mismatch delete the file and recreate), `put_messages`, `get_messages(channel, limit)`, `put_ready/get_ready` (JSON blob).

- [ ] **Step 1: Write failing tests**: `settings_default_when_missing_and_bad_file_renamed`, `cache_rebuilt_when_corrupt` (write garbage bytes, open succeeds, empty) (Review Focus 5), `cache_rebuilt_when_user_version_differs`, `cache_roundtrips_messages_in_id_order`, core: `loaded_token_triggers_me_then_connect`, `cached_ready_marks_store_stale_until_live_ready`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(platform,core): settings, keyring token and sqlite cache`.

---

## Phase 3 — Runtime

### Task 13: `fluxer-devserver` fixture server

**Issue:** #13

**Files:**
- Create: `crates/fluxer-devserver/src/{lib.rs,main.rs,http.rs,gateway.rs,scenario.rs}`, `fixtures/scenarios/basic.toml`
- Test: `crates/fluxer-devserver/tests/scenario.rs`

**Interfaces:**
- Produces: `DevServer::spawn(fixtures_dir: &Path, scenario: &str) -> DevServer { instance_url: Url }` (axum on an ephemeral port): serves `/api/.well-known/fluxer` (endpoints pointing at itself), `/api/v1/auth/login` (accepts `login = "demo"`, `password = "demo"`; `login = "mfa"` returns the MFA fixture, totp code `000000` succeeds), `/users/@me`, `/channels/{id}/messages` paginating `fixtures/rest/messages_page.json` style data generated from the scenario, `POST messages` echoing a `Message` with the request `nonce`, `typing`, `ack`; gateway at `/gateway` speaking the real protocol (HELLO 41250 → expects IDENTIFY → READY from `ready.json`; zstd-stream when requested), then plays the scenario's timeline (`[[event]] after_ms = 500, t = "MESSAGE_CREATE", fixture = "message_create.json"`), and after a send echoes `MESSAGE_CREATE` for it. `basic.toml`: 2 guilds, 6 channels, 120 messages in `#general`, one typing burst, one presence change.
- Binary `fluxer-devserver --fixtures fixtures --scenario basic` prints the instance URL.

- [ ] **Step 1: Write failing test** `client_can_login_and_receive_ready_from_devserver` using `fluxer-api` + `fluxer-gateway` against `DevServer::spawn`; `scenario_events_arrive_in_order`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(devserver): fixture-backed API and gateway for tests`.

### Task 14: `apps/fluxer` runtime (effect executor, config, logging)

**Issue:** #14

**Files:**
- Create: `apps/fluxer/src/{main.rs,runtime.rs,config.rs,logging.rs,debug_info.rs,record.rs}`
- Test: `apps/fluxer/tests/runtime.rs`

**Interfaces:**
- Produces: `Runtime::new(config: Config, paths: Paths) -> Runtime`; `fn start(self) -> (mpsc::Sender<CoreEvent>, mpsc::Receiver<CoreEvent>, Handle)` — a tokio task owning `App`, receiving `CoreEvent`s (from UI and I/O), calling `apply`, executing each `Effect` (`Api` via `ApiClient`, gateway via `Connection`, persist via `fluxer-platform`, notify via Task 23, schedule via `tokio::time::sleep`) and publishing `AppSnapshot` (an `Arc<App>` clone-on-write; `App: Clone`) over a `watch` channel for the UI. Idempotent `Api` GETs retried with backoff (3 tries); everything else fails once → `EffectFailed`.
- `Config` from env/flags: `FLUXER_INSTANCE` / `--instance`, `FLUXER_LOG` (`tracing_subscriber::EnvFilter`), `--devserver [scenario]` (spawns `DevServer`, points instance at it, logs in as demo automatically), `--record <dir>` (tee of gateway frames and REST bodies to files with `Authorization`, `token`, `email` values replaced by `"<redacted>"`), `--debug-info` (prints version, git sha, OS, GPU adapter name via `wgpu::Instance::enumerate_adapters`, backend, paths). Logging: `tracing-appender` daily rotation in `paths.log_dir`, plus stderr; panic hook writes `panic-<ts>.txt` there.

- [ ] **Step 1: Write failing tests**: `runtime_logs_in_against_devserver_and_reaches_ready` (observe `AppSnapshot` until `session.auth` is `LoggedIn` and guilds non-empty), `record_mode_redacts_tokens` (grep recorded files for the demo token → absent).
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(app): effect runtime, config, logging and record mode`.

### Task 15: `fluxer-status-api` stub server

**Issue:** #15

**Files:**
- Create: `crates/fluxer-status-api/src/{lib.rs,server.rs,ws.rs,payload.rs}`
- Test: `crates/fluxer-status-api/tests/server.rs`

**Interfaces:**
- Produces: `StatusApi::start(config: StatusApiConfig { enabled, token: SecretString, port: u16 = 21863, app: AppInfo { version, channel: "stable", platform } }) -> StatusApi`; `fn publish(&self, status: Option<VoiceStatusPayload>)` (pushes only when the JSON changed); `fn set_token`, `fn stop`. Behaviour per `fork:fluxer_desktop/src/main/StatusApi.ts`: bind `127.0.0.1` only; `GET /status?token=` → 200 JSON `{type:"hello",version:1,app:{version,channel,platform},voice_status:null}` with `Cache-Control: no-store`; wrong token / non-loopback / disallowed `Origin` → 403; disabled → 404; non-GET → 405; WebSocket upgrade on same path (tokio-tungstenite server side): send `hello` then `{type:"voice_status",data:null}`, answer `{"op":"get_voice_status"}`, PING every 15 s, drop after 45 s silence, max 16 clients (503). `VoiceStatusPayload`, `VoiceStatusChannel`, `VoiceStatusParticipant` typed exactly as `fork:packages/desktop_ipc/src/DesktopBridgeTypes.ts:329-371` (camelCase serde).
- Origin rule: allowed if header absent, `"null"`, non-http(s) scheme, or host in {`127.0.0.1`, `localhost`, `[::1]`}.

- [ ] **Step 1: Write failing tests**: `get_hello_with_valid_token`, `wrong_token_403`, `web_origin_403_localhost_ok`, `disabled_404`, `ws_sends_hello_then_voice_status_null`, `ws_get_voice_status_op_replies`, `publish_only_pushes_on_change`, `17th_client_gets_503`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(status-api): companion status server with Foundation payload`.

---

## Phase 4 — UI

### Task 16: Theme tokens, fonts, icons (`fluxer-ui::theme`, `xtask gen-theme`)

**Issue:** #16

**Files:**
- Create: `xtask/src/gen_theme.rs`, `crates/fluxer-ui/src/theme/{mod.rs,tokens.rs (generated),palette.rs,fonts.rs,icons.rs}`, `crates/fluxer-ui/assets/fonts/` (copied from `fork:packages/fonts/files/FluxerSans*`, `FluxerMono*` with `fork:packages/fonts/LICENSE-IBM-PLEX.txt` and `NOTICE.md`), `crates/fluxer-ui/assets/icons/` (SVGs the Foundation screens use, copied from the web app)
- Test: `crates/fluxer-ui/tests/theme.rs`, `xtask/tests/gen_theme.rs`

**Interfaces:**
- Produces: `cargo xtask gen-theme --fork <path>` parses `fork:fluxer_app/src/features/theme/styles/generated/color-system.css` (`:root, .theme-dark` block) and `fork:fluxer_app/src/app/globals.css` (`--radius-*`, `--spacing-*`, `--layout-*`) and `message-layout.css` into `tokens.rs`: `pub struct Tokens { pub colors: Colors, pub radii: Radii, pub spacing: Spacing, pub layout: Layout }` with `pub const DARK: Tokens`. HSL strings with `calc(var(--saturation-factor) * N%)` resolved with factor 1; `var(--instance-brand-primary, hsl(242,70%,55%))` resolves to the fallback. `Layout { guild_list_width: 72.0, sidebar_width: 320.0, header_height: 56.0, member_list_width: 264.0, message_avatar: 40.0, message_gutter: 12.0, message_line_height: 22.0, guild_icon: 44.0, guild_item_box: 48.0 }`.
- `fonts::load() -> Vec<Cow<'static, [u8]>>` for iced `.font()`; `FONT_SANS: Font = Font::with_name("Fluxer Sans")`, `FONT_MONO`. `icons::svg(name: IconName) -> iced::widget::svg::Handle` (static includes).
- `palette::Theme` implementing iced's theme/catalog traits from `DARK`.

- [ ] **Step 1: Write failing tests**: `gen_theme_resolves_background_primary_to_hsl_258_10_5`, `brand_primary_uses_fallback_hsl_242_70_55`, `layout_constants_match_spec` (72/320/56/264/40/12/22), `fonts_load_and_include_fluxer_sans`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(ui): generated theme tokens, fonts and icons`.

### Task 17: iced application shell and login screen

**Issue:** #17

**Files:**
- Create: `crates/fluxer-ui/src/{lib.rs,app.rs,message.rs,screens/mod.rs,screens/login.rs,widgets/mod.rs,widgets/text_input.rs,widgets/button.rs}`
- Modify: `apps/fluxer/src/main.rs` (launch `fluxer_ui::run(runtime_handles)`)
- Test: `crates/fluxer-ui/tests/login_view.rs`

**Interfaces:**
- Produces: `fluxer_ui::run(snapshot: watch::Receiver<Arc<App>>, events: mpsc::Sender<CoreEvent>) -> iced::Result`; `enum UiMessage { Core(CoreEvent), Snapshot(Arc<App>), Login(login::Message), Main(main::Message), Settings(settings::Message), Window(WindowEvent) }`; `fn view(app: &App, local: &Local) -> Element<UiMessage>` routing by `app.session.auth`.
- `screens::login`: fields instance URL (prefilled from settings), login, password, "Log in" button; TOTP step when `AwaitingTotp`; inline error text for `AuthError::{InvalidCredentials, CaptchaRequired("This instance requires a captcha; log in once from the web app or disable captcha."), IpAuthorizationRequired, Network, SessionExpired}`; Enter submits. Emits `UserAction::{SetInstance, SubmitLogin, SubmitTotp}`.

- [ ] **Step 1: Write failing tests**: `login_view_shows_totp_field_when_awaiting_totp`, `login_view_shows_captcha_message` (render to offscreen and assert the string is in the widget tree via a test-only `view_to_text()` helper — a pure function walking the element tree isn't exposed by iced, so implement `screens::login::model(&App) -> LoginModel { show_totp, error_text, .. }` and test that instead; `view` consumes the model).
- [ ] **Step 2–5:** FAIL → implement → PASS (plus manual: `cargo run -p fluxer -- --devserver` shows the login screen and logs in as demo) → commit `feat(ui): iced shell and login screen`.

### Task 18: Main layout: guild rail, channel sidebar, header, member list

**Issue:** #18

**Files:**
- Create: `crates/fluxer-ui/src/screens/main/{mod.rs,guild_rail.rs,sidebar.rs,header.rs,member_list.rs,model.rs}`, `crates/fluxer-ui/src/widgets/{resizable_split.rs,tooltip.rs,badge.rs}`
- Test: `crates/fluxer-ui/tests/main_model.rs`

**Interfaces:**
- Consumes: selectors from Tasks 9–11 (`guild_order`, `channel_tree`, `dm_list`, `member_list`, `unread`, `mention_count`, `display_name`).
- Produces: `main::model(&App) -> MainModel { guilds: Vec<GuildRailItem { id, name, icon_url: Option<Url>, acronym, selected, unread, mentions }>, sidebar: SidebarModel, header: HeaderModel { channel_name, topic }, members: Option<Vec<MemberGroupModel>> }`; `fn view(&MainModel, &Local) -> Element<main::Message>`; `enum main::Message { SelectGuild(Option<Snowflake>), SelectChannel(Snowflake), SidebarResized(u16), ToggleMembers, OpenSettings }` mapped to `UserAction`s. Dimensions from `Tokens::layout`; guild icons 44 px rounded (radius 50% selected → 16 px per the web app's hover animation end state), unread pill on the left of the rail, mention badge red `status_danger`.

- [ ] **Step 1: Write failing tests**: `main_model_marks_selected_guild_and_channel`, `acronym_for_guild_without_icon` (initials of words, max 4), `member_list_hidden_when_toggled_off`.
- [ ] **Step 2–5:** FAIL → implement → PASS → screenshot `docs/screenshots/main-empty.png` vs Electron → commit `feat(ui): main three-pane layout`.

### Task 19: `rich_text` widget from the Markdown AST

**Issue:** #19

**Files:**
- Create: `crates/fluxer-ui/src/widgets/rich_text/{mod.rs,ast_to_spans.rs,code_block.rs}`
- Modify: `crates/fluxer-ui/Cargo.toml` (`fluxer_markdown_parser = { git = "ssh://git@git.forked.io/charles/fluxer.git", rev = "<fork main sha>" }`, crate path `packages/markdown_parser/rust`)
- Test: `crates/fluxer-ui/tests/rich_text.rs`

**Interfaces:**
- Consumes: `fluxer_markdown_parser::{MarkdownParser, ParserFlags, EmojiContext, Node}`.
- Produces: `fn parse_message(content: &str) -> Vec<Node>` (flags = `ParserFlags::ALL` minus `HEADINGS|LISTS|TABLES|ALERTS` to match message rendering; `EmojiContext::default()`); `fn rich_text<'a>(nodes: &'a [Node], ctx: &'a RenderCtx { resolve_user: &dyn Fn(Snowflake)->String, resolve_channel: .., resolve_role_color: .. }) -> Element<'a, UiMessage>` producing iced `rich_text` spans: Strong → bold, Emphasis → italic, Underline, Strikethrough, Spoiler → hidden until clicked (toggle per span index in local state), InlineCode → mono on `background_secondary_alt` rounded 3 px, CodeBlock → mono block with language label (highlighting is sub-project 4), Link → `text_link` colour + `on_link_click` opens system browser via effect `Effect::OpenUrl` (add variant in core), Mention → `brand_primary` pill `@name`/`#channel`, Timestamp → formatted local time per style, Emoji::Standard → text, Emoji::Custom → `:name:` placeholder (images sub-project 4), Blockquote → left bar 4 px.
- Unknown/unsupported nodes render their plain text (via `plaintext::render_ast_to_plaintext`), never nothing.

- [ ] **Step 1: Verify the git dependency resolves** on the Linux runner (SSH deploy key with read access to `charles/fluxer`, added by Charles as a repo secret `FORK_DEPLOY_KEY`; CI step writes it to `~/.ssh` and sets `CARGO_NET_GIT_FETCH_WITH_CLI=true`). If Charles declines a deploy key, vendor `packages/markdown_parser/rust` into `third_party/fluxer_markdown_parser/` with its licence and a `VENDORED_FROM` file naming the fork commit; apply the same rule to every fork crate in later tasks.
- [ ] **Step 2: Write failing tests** on the span model (`fn spans(nodes) -> Vec<SpanModel { text, bold, italic, strike, underline, mono, color, link, spoiler }>` tested instead of pixels): `bold_italic_nest`, `inline_code_is_mono`, `mention_user_resolves_name`, `link_has_url`, `unsupported_node_falls_back_to_plaintext` (construct a `Table` node).
- [ ] **Step 3–6:** FAIL → implement → PASS → commit `feat(ui): rich text from the native Markdown parser`.

### Task 20: `message_list` virtualised widget, message rows, composer

**Issue:** #20

**Files:**
- Create: `crates/fluxer-ui/src/widgets/{message_list.rs,message_row.rs,composer.rs,day_separator.rs}`, `crates/fluxer-ui/src/screens/main/messages.rs`
- Test: `crates/fluxer-ui/tests/message_list.rs`

**Interfaces:**
- Consumes: `timeline()` selector (Task 10), `rich_text` (Task 19), `avatar` (Task 21).
- Produces: `message_list::MessageList` — a custom iced `Widget` that lays out only visible rows: `fn new(items: &[TimelineItem], measure: &dyn Fn(&TimelineItem, width) -> f32, render: &dyn Fn(&TimelineItem) -> Element) -> Self`; keeps `anchor: Option<(Snowflake, f32 offset)>` so prepending older messages does not move content; `on_reach_top: Message` fired when scrolled within 600 px of the top; `on_new_message_while_scrolled_up` shows a "Jump to present" pill. Row heights cached by message id and width.
- `message_row::view(record, grouped, ctx)`: non-grouped row = 40 px avatar, name (role colour), timestamp `HH:MM` (tooltip full date), content; grouped row = hover timestamp in the gutter; `Pending` at 50 % opacity, `Failed` with red "Failed to send — Retry" (emits `UserAction::RetrySend(nonce)`); `edited_timestamp` adds "(edited)".
- `composer::view(draft, placeholder: "Message #channel")`: multi-line text input growing to 50 % of the view; Enter sends (`UserAction::SendDraft`), Shift+Enter newline; emits `DraftChanged` on edit; typing indicator line below ("A is typing…", "A and B are typing…", "Several people are typing…").

- [ ] **Step 1: Write failing tests** on the layout engine (pure part, `message_list::layout(items_heights, viewport, scroll) -> VisibleRange`): `only_visible_rows_are_laid_out`, `prepend_keeps_anchor_row_in_place`, `reach_top_fires_once_per_page`, `typing_summary_strings` (1, 2, 3+ users).
- [ ] **Step 2–5:** FAIL → implement → PASS → manual run against devserver scrolling 120 messages + live inserts → commit `feat(ui): virtualised message list and composer`.

### Task 21: `avatar` widget and image cache

**Issue:** #21

**Files:**
- Create: `crates/fluxer-ui/src/widgets/avatar.rs`, `crates/fluxer-platform/src/images.rs`, `crates/fluxer-core/src/media_urls.rs`
- Test: `crates/fluxer-core/tests/media_urls.rs`, `crates/fluxer-platform/tests/images.rs`

**Interfaces:**
- Produces (core, pure): `fn avatar_url(endpoints: &Endpoints, user: &UserPartial, size: u16) -> AvatarSource { Url(Url) | Default(u8 index) }` porting `fork:fluxer_app/src/features/user/utils/AvatarUtils.ts:170-250` (`{media}/avatars/{id}/{hash}.webp?size={snapped}` through `buildMediaProxyURL` — port that function too; default index = `(id >> 22) % 6` or whatever `getDefaultAvatarIndex` does — copy exactly); `fn guild_icon_url(endpoints, guild, size)`.
- Produces (platform, I/O): `ImageCache::new(paths, max_mem_bytes: 64 MiB)`; `async fn get(&self, url: &Url) -> Result<image::RgbaImage>` (reqwest → decode with `image` + WebP via `libfluxwebp` or `image`'s webp feature; disk cache in `cache_dir/images/<sha256>`; LRU in memory). Images stay out of `fluxer-core` (they are view data, not app state): `fluxer-ui` receives an injected `Arc<dyn ImageLoader>` (`fn load(&self, Url) -> BoxFuture<'static, Result<RgbaImage>>`, defined in `fluxer-ui`, implemented by `fluxer-platform::ImageCache`) and loads through `iced::Task::perform` in its `update`. This is the single sanctioned I/O boundary in `fluxer-ui`; record it in `crates/fluxer-ui/README.md` and in `CLAUDE.md`.
- `avatar::view(source, size, presence: Option<UserStatus>)`: circle clip, default avatars `assets/avatars/{0..5}.png` copied from the web app, presence dot colours from tokens.

- [ ] **Step 1: Write failing tests**: `avatar_url_matches_web_app_for_known_hash` (value computed by running the TS function once; paste expected string), `default_avatar_index_matches`, `image_cache_hits_disk_after_first_fetch` (wiremock serves PNG once; second call no request).
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(ui): avatars with cached image loading`.

### Task 22: Settings skeleton and parity list

**Issue:** #22

**Files:**
- Create: `xtask/src/extract_parity.rs`, `xtask/src/parity_check.rs`, `docs/parity/settings.toml`, `crates/fluxer-ui/src/screens/settings/{mod.rs,nav.rs,placeholder.rs,companion_apps.rs,account.rs,appearance.rs,notifications.rs}`, `crates/fluxer-core/src/settings_tabs.rs`
- Test: `xtask/tests/parity.rs`, `crates/fluxer-ui/tests/settings_nav.rs`

**Interfaces:**
- `cargo xtask extract-parity --fork <path>` parses the 21 `fork:fluxer_app/src/features/user/components/settings_utils/search_index/*Index.ts` files (regex over `id:`, `tabType:`, `sectionId:`, `audience:`, `tags:`, and the `label` descriptor's `message:` string resolved from the same file) into `docs/parity/settings.toml`: `[[setting]] id, tab, section, label, audience, tags, status = "planned", owner = "<sub-project number>"`. Expected 117 entries. Re-running merges: new ids appended, existing statuses kept.
- `cargo xtask parity-check` fails if any `[[setting]]` lacks `status ∈ {done, planned, dropped}` or `owner`, or if `extract-parity --dry-run` would add ids.
- `settings_tabs::TABS: [SettingsTab]` in the web app's display order (`fork:…/SettingsConstants.tsx:150-292`): group "Your account": my_profile, account_security, privacy_safety, linked_accounts, authorized_apps, blocked_users, devices; "Billing": plutonium, gift_inventory; "App settings": appearance, themes, notifications, chat_settings, voice_video, accessibility, language, keybinds, desktop_settings, advanced_settings; "Developer": applications, embed_debugger, component_gallery. Nav labels as in the web app ("Look and feel", "Messages and media", "Shortcuts").
- `settings::view(&App)` — left nav + content; implemented panels: Account (username, email, log out), Appearance (theme: Dark only, placeholder note), Notifications (desktop notifications on/off, stored in `LocalSettings`), Companion apps (toggle, URL `ws://127.0.0.1:21863/status?token=…` copy button, regenerate token); every other tab/section shows `placeholder::view(tab, owner)` ("Coming in sub-project N").

- [ ] **Step 1: Write failing tests**: `extract_parity_finds_117_items` (against the fork checkout; test skipped with a clear message when `FLUXER_FORK_PATH` is unset), `parity_check_fails_on_missing_status`, `settings_tabs_in_web_app_order`, `companion_apps_regenerate_changes_token`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(ui): settings skeleton and settings parity list`.

### Task 23: Native notifications

**Issue:** #23

**Files:**
- Create: `crates/fluxer-platform/src/notify/{mod.rs,linux.rs,windows.rs}`, `crates/fluxer-core/src/notifications.rs`
- Test: `crates/fluxer-core/tests/notifications.rs`

**Interfaces:**
- Core: on `MessageCreate` that mentions the current user (`mentions` contains self, or `mention_everyone` and channel allows) or arrives in a DM, when the channel is not selected **or** the window is unfocused (`UiState.window_focused`, set by `UserAction::WindowFocus(bool)`), emit `Effect::Notify(Notification { title: "<author> in #channel" | "<author>", body: plaintext(content) truncated 200, icon: AvatarSource, channel_id, message_id })`; respect `LocalSettings.notifications_enabled`.
- Platform: `trait Notifier { fn notify(&self, n: &Notification) -> Result<()> }`; Linux impl via the fork crate `fluxer_linux_notifications` (git dep; falls back to `notify-rust` if its API is napi-only — check `fork:fluxer_desktop/native/linux-notifications/src` first and record the finding in the README), Windows impl via `notify-rust`/`tauri-winrt-notification`. Clicking a notification → `UserAction::SelectChannel` (where the backend supports actions).

- [ ] **Step 1: Write failing tests** (core): `mention_in_unselected_channel_notifies`, `message_in_selected_focused_channel_does_not_notify`, `dm_notifies_even_without_mention`, `notifications_disabled_suppresses`.
- [ ] **Step 2–5:** FAIL → implement → PASS → manual check on Linux (KDE) → commit `feat: native mention notifications`.

### Task 24: Screenshot test harness and golden images

**Issue:** #24

**Files:**
- Create: `crates/fluxer-ui/tests/screenshots.rs`, `crates/fluxer-ui/src/testing/{mod.rs,offscreen.rs}`, `fixtures/golden/{login.png,main-general.png,settings-appearance.png}`, `docs/screenshots/README.md` (how to capture the Electron side-by-side)
- Modify: `xtask/src/main.rs` (run these when `FLUXER_SCREENSHOT_TESTS=1`), `.forgejo/workflows/ci.yaml` (set the var on Linux; install `mesa-vulkan-drivers` lavapipe; `WGPU_BACKEND=vulkan`, `VK_ICD_FILENAMES` for lavapipe)

**Interfaces:**
- Produces: `testing::render(view: Element<UiMessage>, size: (u32,u32)) -> RgbaImage` using iced's renderer against an offscreen `wgpu` texture; `testing::assert_matches_golden(name, image, tolerance = 0.5 % differing pixels)`; `UPDATE_GOLDEN=1` rewrites goldens.

- [ ] **Step 1: Write failing tests** `login_screen_matches_golden`, `main_screen_with_basic_scenario_matches_golden`, `settings_appearance_matches_golden` (state built from fixtures, no devserver).
- [ ] **Step 2–5:** FAIL → implement → generate goldens → PASS on Linux CI → commit `test(ui): offscreen screenshot tests`.

---

## Phase 5 — Release

### Task 25: Packaging and release workflow

**Issue:** #25

**Files:**
- Create: `xtask/src/package.rs`, `packaging/linux/{fluxer-native.desktop,fluxer-native.svg,AppRun}`, `packaging/windows/fluxer-native.ico`, `.forgejo/workflows/release.yaml`
- Modify: `apps/fluxer/Cargo.toml` (`[package.metadata.winres]` icon), `apps/fluxer/build.rs` (`winres` on Windows)

**Interfaces:**
- `cargo xtask package --target linux` → `dist/Fluxer-Native-<version>-linux-x86_64.AppImage` (release build; `appimagetool` downloaded and sha-verified by xtask; bundles the binary, desktop file, icon; `linuxdeploy` not required because the binary links system Vulkan/Wayland dynamically and everything else statically). `--target windows` → `dist/Fluxer-Native-<version>-win-x64.exe` (portable) + `SHA256SUMS`. Version = `native-YYYY.MMDD.N` derived from the tag or `0.0.0-dev+<sha>`.
- `release.yaml`: `workflow_dispatch` with input `version`; Linux job builds and uploads the AppImage, Windows job the exe; a final job creates the Forgejo release `native-<version>` with both assets and `SHA256SUMS` via the API (token from a repo secret, never echoed).

- [ ] **Step 1: Write failing test** `xtask/tests/package.rs::package_produces_appimage_on_linux` (skipped off-Linux; checks file exists, is executable, `--appimage-extract` works, and `squashfs-root/usr/bin/fluxer --debug-info` exits 0).
- [ ] **Step 2–5:** FAIL → implement → PASS → dispatch `release.yaml` once with version `2026.1111.0` → verify assets → commit `build: AppImage and Windows packaging with release workflow`.

### Task 26: Acceptance pass and documentation

**Issue:** #26

**Files:**
- Create: `docs/acceptance/2026-11-foundation.md` (checklist of the spec's §9 criteria with evidence links), `docs/screenshots/*.png` (side-by-side with the Electron app for login, main, settings)
- Modify: `README.md` (install/run instructions), crate `README.md`s (final APIs), `CLAUDE.md` (any convention that changed)

- [ ] **Step 1:** Run `cargo xtask ci` on both runners from `main`; attach run links.
- [ ] **Step 2:** Run the Linux AppImage and the Windows exe against the devserver and against `fluxer.forked.io` with Charles's account **only when Charles does it** (the agent never holds his credentials); tick §9 items 1–10 with evidence (screenshot or log line). Cold start timing via `--debug-info --time-startup` printed by the runtime.
- [ ] **Step 3:** For each unmet criterion open a follow-up task in `docs/superpowers/plans/2026-11-11-foundation.md` under "Follow-ups" rather than marking Foundation done.
- [ ] **Step 4: Commit** `docs: Foundation acceptance record`.

## Follow-ups

From the acceptance pass of Task 26 (`docs/acceptance/2026-11-foundation.md`). Foundation is
done when the criteria below can be ticked; until then it is not. Each follow-up is a Forgejo
issue; give it a branch `task/<issue>-<slug>` and a PR like any other task.

**Criteria that are not met in the code**

- [ ] **F1 (criterion 3, issue #60): mark channels read.** Nothing emits
  `UserAction::MarkRead`, so unread and mention badges never go down. `fluxer-ui` emits it
  when the selected channel shows its newest message while the window is focused; test in
  `crates/fluxer-ui/tests/message_view.rs`.
- [ ] **F2 (criterion 9, issue #58): run the status API from `apps/fluxer`.** Start
  `fluxer_status_api` according to `LocalSettings.status_api` (enabled, token), follow the
  toggle and "Regenerate" at run time, report a busy port without failing; test against the
  devserver in `apps/fluxer/tests/runtime.rs`.

**Criteria that cannot be verified yet**

- [ ] **F3 (criterion 10, issue #96): `--time-startup`.** Print the time from process start
  to the first frame, as Task 26 Step 2 assumed. Touches `apps/fluxer` and `fluxer-ui`.
- [ ] **F4 (criterion 4, issue #97): 5,000+ messages.** A long-history devserver scenario,
  a paging test over all of it, and a frame-time number for "without jank".
- [ ] **F5 (criteria 6 and 10, issue #93): Windows runner without `opengl32.dll`.** Until
  the renderer tests and the packaged-exe launch check run there, "green on Windows" does
  not show that a window opens.

**Known gaps behind criterion 6 (notifications)**

- [ ] **F6 (issue #54):** the author's avatar as the notification icon (`icon: AvatarSource`).
- [ ] **F7 (issue #55):** raise the window on click; application identity (icon, desktop
  entry, Windows application id, so that toasts are not attributed to PowerShell).

**Found during the pass**

- [ ] **F8 (issue #98):** without a display the client panics (exit 101) instead of exiting
  with status 1.

**Only Charles can do these (issue #99)**

- [ ] Merge the task PRs into `foundation` and `foundation` into `main`; CI green on both
  runners from `main` (criterion 10, Task 26 Step 1).
- [ ] Dispatch `release.yaml` with version `2026.1111.0` and check the release assets
  (criterion 10; left over from Task 25 Step 5).
- [ ] Run the AppImage and the Windows exe against `fluxer.forked.io` with his account and
  tick criteria 1, 3, 5, 6 and 7 in the acceptance record (Task 26 Step 2).
- [ ] Capture the Electron side of the side-by-side screenshots (criterion 2).
