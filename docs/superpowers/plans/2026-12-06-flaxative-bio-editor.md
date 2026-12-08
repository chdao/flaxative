# Bio Editor Implementation Plan (#1098, a slice of sub-project 20)

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** "About me" on Settings → Profile becomes a rich field built from the message composer's parts: Markdown highlighted as typed, custom emoji and mentions of the saved bio shown by name, `:name` completion in a popup, an emoji button that opens the emoji picker's emoji tab, the counter inside the field, and the original's "About me is too long" alert. The same field edits the community bio once community profiles (#1092) have merged. Charles asked for this on 2026-12-06 and will not be asked again before the build: the spec's §15 lists every choice made for him.

**Architecture:**
- `flaxative-core`: `chat::rich_field` (`RichField`, the span upkeep moved out of the composer, `hydrate` from wire text to display text and spans); `content::convert_raw`; emoji completion outside any channel; `profile_edit::bio` (`BioEditor`, `BioAction`, the invariant that ties the editor to the draft's wire text, the limit); the selector `bio_editor`. No I/O, no new effect.
- `flaxative-ui`: the composer's view state `Mirror` moved to `widgets::composer` and made public, the text area's metrics and a form key context, a bio flavour of the highlighter; the picker's pick-one mode with an owner; `widgets::rich_field`, the form field; the bio row of `screens/settings/profile.rs` and the picker's layer over the settings in `app.rs`.
- `fluxer-devserver`: the server's custom emoji rewriting of the global bio, two scenarios.
- No protocol change, no runtime change (`apps/flaxative` gains only the acceptance test).

**Tech Stack:** Rust 1.98.1, iced 0.14, tokio, axum devserver, as before. **No new dependency**, not even a dev-dependency (`proptest` is already in `flaxative-core`'s dev-dependencies, `profile_form.proptest-regressions`). A task that finds it needs one stops and says so.

**Spec:** `docs/superpowers/specs/2026-12-06-flaxative-bio-editor-design.md` (cited as *spec §n*; its decisions as *Q1–Q14*). The original web client is the fork at `ba98441b4`, read only (*original*; paths `fork:` from the fork's root, `MP/` = `fork:fluxer_app/src/features/user/components/modals/tabs/`, `app/` = `fork:fluxer_app/src/features/`). The Profile plan this extends is `docs/superpowers/plans/2026-11-20-profile.md`; the community profiles plan it meets in Tasks 11 and 12 is `2026-12-06-flaxative-community-profiles.md` (branch `spec-1092` until it merges). The agent contract is `CLAUDE.md`.

## Global Constraints

- **Tracking issue: #1098.** Every commit carries `Refs #1098` and its task issue. The main session creates the task issues before a wave starts (label `task`, milestone of sub-project 20, title `Bio editor <N>: <name>`, body linking #1098 and this plan). Commit trailer: `Co-Authored-By: Claude <the implementing model> <noreply@anthropic.com>`.
- **Agents commit on their own branch only** (`CLAUDE.md`, Git): no push, no merge, no PR, no CI dispatch, no issue comment. The main session reviews, runs the gate, merges and pushes.
- Everything in the earlier plans' Global Constraints still applies:
  - The crate rules of `CLAUDE.md`. `flaxative-core` has no I/O and no clock. `flaxative-ui` gains **no** I/O path: the field edits store state, the picker's pictures come through `images::Images` as they do today.
  - **Server data never panics the client.** A bio of any bytes the server can send (unbalanced `<`, ids that overflow, a token cut by the limit, 4000 units of emoji) fills the field or stays literal; nothing panics. Pinned by the property tests of Tasks 1 and 5.
  - Nothing on Charles's desktop: every `cargo` command outside `cargo xtask ci` runs under `dbus-run-session` with `FLUXER_GAMES_FORBID=1 FLUXER_OVERLAY_FORBID=1 FLUXER_CAMERA_FORBID=1 FLUXER_KWIN_FORBID=1 FLUXER_NO_DESKTOP_NOTIFICATIONS=1`.
  - **Never contact an instance.** Every test uses the devserver or fixtures. Never read the real profile directory, the keyring, the state directory or any secrets file.
- **Values, verbatim from the original (spec §3.1, §9.2):** wrapper radius 8 px, border 1 px (`background_modifier_accent`; focus `background_modifier_accent_focus`; error `status_danger`); input 14 px on 20 px lines, 16 px left, 10 px above and below, 100 px high; actions column at least 48 px wide, padding 10 × 12; emoji button 32 px square, radius 4, `IconName::Smiley` at 20 px, `text_tertiary`, `text_primary` on hover and while the picker is open; counter 12 px on 16 px lines, danger under 50 left; description 14 px, 8 px above; the popup above the field, the field's width, `composer::POPUP_OFFSET` away; completion trigger `:` plus two or more of `[a-z0-9_+~-]` at a word start, at most 10 results; wrap keys Ctrl+B `**`, Ctrl+I `*`, Ctrl+U `__`, Ctrl+Shift+S `~~`; the community bio's limit `min(max_bio_length, 320)`.
- **Strings, word for word** (each a `pub const` beside its widget or selector, its doc comment naming the original's file:line): "About me" and "You can use links, emoji, and Markdown." and the placeholder (the existing `profile::{ABOUT_ME, BIO_DESCRIPTION, BIO_PLACEHOLDER}`); "Open emoji picker" (`BioEditor.tsx:27`); "About me is too long" (`:29-32`); "Shorten your about me and try again." (`:33-36`); "{n} characters left" and "1 character left" (`app/ui/character_counter/CharacterCountMessages.ts:5-8`).
- **Privacy (spec §7):** no bio text, display or wire, in a log or a `Debug` output. `Debug` of every new type shows lengths (`profile_edit::TextLen`). The acceptance test asserts it on the captured log.
- **Goldens are never rendered on the host.** A UI task writes its scenes (code in `crates/flaxative-ui/tests/screenshots.rs`, the `BIO_EDITOR_SCREENS` const and its `bio_editor_screens_are_in_the_suite_and_described` test in `screenshot_suite.rs`, a row each in `docs/screenshots/README.md`) and lists the new and the redrawn scene names in its report. It does **not** run `UPDATE_GOLDEN=1`. The main session draws the PNGs on lavapipe in the CI image and commits them, with their copies in `docs/screenshots/`, on the task branch before review. Because comparison tolerates 0.5 % of pixels, every small element has a behaviour test beside its scene (named in each task).
- **Goldens that may change:** only those that show the "About me" row, redrawn by Task 10: `settings_profile`, `settings_profile_dirty`, `settings_profile_flash`, `settings_profile_image_refused`, `settings_profile_narrow`, `settings_profile_no_banner`, `settings_profile_unclaimed`, `settings_profile_local_time`, `light_settings_profile`, and `settings_profile_community_tag`, `settings_profile_name_style`, `settings_profile_name_style_personal` with their `light_` twins **only if** the row is inside their frame (Task 10 reports which). Tasks 7 and 8 change **no** golden: the composer's and the custom status modal's scenes stay byte-identical. Any other changed golden is a defect.
- **The gate, per task:** `cargo xtask ci` green locally (the host has no lavapipe, so the screenshot step stays off there) plus `cargo clippy --workspace --all-targets --target x86_64-pc-windows-gnu -- -D warnings`. The main session then runs CI on both runners after the merge into the integration branch.
- **Resource rules for agents:** at most **4 compiling agents across all workflows**, each with `CARGO_BUILD_JOBS=6 CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_INCREMENTAL=0`, one target dir per worktree (as `CLAUDE.md`, Git), deleted at merge. Check free memory (at least 20 GB) and disk before a wave. No binaries or large logs in temporary directories.
- **Repository and branching:** the main session cuts **`feat-bio-editor`** from `origin/settings` before Task 1 (Decision 1). Task branches `be-<N>-<slug>` from it, each in its own worktree. The main session merges a reviewed, green task branch into `feat-bio-editor` (`--no-ff`) and deletes the branch, its worktree and its target dir. `feat-bio-editor` merges into `settings` once Task 13 is green. Never `git stash`; never merge your own branch.
- **CHANGELOG:** Task 10 adds one line under `## Unreleased`, `### Highlights`; Task 12 one under `### Other`. Other tasks add none.
- **Registries are append-only; registration files take short additions and conflicts keep both sides:** `UserAction`, `ProfileAction`; `lib.rs`/`mod.rs`, READMEs, `crates/flaxative-core/src/{app.rs,event.rs}`, `crates/flaxative-ui/tests/{screenshots.rs,screenshot_suite.rs}`, `docs/parity/*`.

## Decisions made in the plan

1. **An integration branch.** `settings` feeds the nightly, and a field whose picker does not open yet must not ship. The work gathers on `feat-bio-editor` and reaches `settings` in one merge (two, if Tasks 11 and 12 follow later; see the waves).
2. **The draft stays the wire text** (spec §5.1, Q4). `ProfileDraft.bio`, `ProfileField::Bio`, `dirty`, `request`, `Rebase` and the preview are not touched. The editor is extra state beside the form, refilled whenever the draft's bio is not the wire text it remembers.
3. **`ProfileField::Bio(String)` stays** as "set the bio's wire text". The page stops sending it; tests and #1092's `CommunityField::Bio` keep the same meaning, and the invariant refills the editor after either.
4. **The span helpers move, the composer does not change.** `replace`, `adjust_spans` and `clamp_boundary` (`chat/composer.rs:1435-1514`) move to `chat/rich_field.rs` as `pub(crate)` functions and as `RichField`'s methods; `composer.rs` imports them. `Draft` keeps its fields; it is not rebuilt on `RichField`.
5. **`convert` is split, not changed.** `content::convert_raw` is today's body without the final trim; `convert` calls it and trims. Every existing caller keeps its result.
6. **`profile_edit::reduce` gains one input**, `&bio::Env<'_>` (`users`, `channels`, `expressions`, `guilds`, `settings: &ChatSettings`, borrowed from the store at the call in `app.rs:1004`). It is used for filling, for the conversion rules and for the popup's results. The form's own rules stay free of it.
7. **The limit's cut works on the inserted run** (spec §5.4): the changed region is found from the common prefix and suffix of the old and new display text (as `adjust_spans` finds it); the run is first cut to `max` UTF-16 units, then shortened one character at a time from its end until `utf16_len(wire) <= max`. A shrinking edit is never refused.
8. **`Mirror` moves to `widgets::composer`** with its tests; the composer screen imports it. Its fields stay private; it gains nothing but `pub` on the type and on the methods the composer screen already calls.
9. **The text area takes its metrics as a value.** `widgets::composer::Metrics { size, line_height, padding_y }` with `Metrics::CHAT` (today's constants) and `Metrics::FORM` (14, 20, 10). `text_area` and `with_placeholder` take it; the composer passes `CHAT`. The form's placeholder wraps (`--composer-placeholder-white-space: normal`), the chat's keeps its one line.
10. **The picker's messages keep their route.** Over the settings, `expressions::over` maps to the same `UiMessage::Main(main::Message::Expressions(..))` the main screen uses, so the picker's scroll, focus, resize and Escape housekeeping in `app.rs` serve both. `main::update` hands a taken pick to its owner: the custom status modal, or (owner `Bio`) `UserAction::Profile(ProfileAction::Bio(BioAction::Emoji(..)))`.
11. **The owner is a type from the start.** `BioOwner::{Global, Community(Snowflake)}` exists from Task 4, but until Task 11 `bio::sync` only ever produces `Global`. Task 11 is the only task that reads #1092's `ProfileScope`.
12. **Search keywords.** "Bio" and "About" are added to the "About me" row's keywords (`search_keywords.rs:150`), completing the original's list (spec §12). No row is added, so `tests/form_widgets_settings_rows.txt` does not change.

---

## Review Focus

1. **The form is dirty, or the bio changes, without the user typing.** Filling the editor must never write the draft; only an edit through the field does. A saved bio with a literal `:smile:`, an unknown `<@id>` or a role mention must open clean and stay byte-identical through Save of another field. Pinned by `filling_never_touches_the_draft` and the property test `editor_wire_equals_draft_bio` (Task 5), and `another_field_saved_leaves_the_bio_alone` (Task 13).
2. **A token is damaged on the way back.** A span that an edit cuts into must drop to plain text, never send half a token; spans after an edit must still cover their names. Pinned by `spans_survive_any_edit_sequence` and `hydrate_then_wire_is_identity` (Task 1).
3. **Past the limit.** No sequence of typing, pasting, picking and completing may leave a draft bio longer than the limit in UTF-16 units of wire text, including a custom emoji whose wire form is longer than its name. Pinned by `no_sequence_passes_the_limit` (Task 5).
4. **The composer or the custom status modal changes.** Tasks 1, 2, 7 and 8 move or widen shared code. Their existing tests (`chat_composer.rs`, `chat_content.rs`, `chat_autocomplete.rs`, `tests/composer.rs`, `tests/expression_picker.rs`, the custom status tests) pass unchanged, and no golden changes in those tasks.
5. **The picker is left open or steals keys.** Leaving the tab, the settings or the account with the bio's picker open must close it; Escape must close the popup, then the picker, then the alert, and only then anything else. Pinned by `bio_picker_closes_with_its_page` and `escape_order_on_the_profile_page` (Task 10).
6. **Text leaks.** A bio in `Debug` or a log. Pinned by `debug_hides_the_texts` (Tasks 1, 4) and the acceptance test's log assertion (Task 13).
7. **Goldens.** Only the scenes named in Global Constraints may change.

## Dependency graph and waves

```text
Task ← depends on
1 ← —          6 ← 2, 4         11 ← 5, 6, and feat-community-profiles (#1092) merged into settings
2 ← —          7 ← —            12 ← 10, 11
3 ← —          8 ← —            13 ← 1–10 (11 and 12 may follow it; see below)
4 ← 1          9 ← 4, 7
5 ← 2, 4       10 ← 5, 6, 8, 9
```

| Wave | Tasks (parallel within a wave) | What lands |
|---|---|---|
| b1 | 1, 2, 7, 8 | the rich field's pure parts; completion outside a channel; the text area's extractions; the picker's owner |
| b2 | 3, 4 | the devserver's rewriting; the editor's types, actions and stubs |
| b3 | 5, 6, 9 | the editor's reducer; the selector; the form field widget |
| b4 | 10 | the page: the row, the picker over the settings, the alert, the scenes |
| b5 | 13 | the acceptance test, the checklist, parity |
| b6 | 11, then 12 | the community bio, only once #1092 has merged |

Tasks 1 and 2 touch different files of `flaxative-core` (`chat/{rich_field,content,composer}.rs` against `chat/autocomplete.rs`); Tasks 5 and 6 likewise (`profile_edit/bio.rs` against `selectors/profile_edit.rs`); Tasks 7 and 8 different files of `flaxative-ui` (`widgets/composer.rs`, `screens/main/composer/` against `screens/main/expressions/`). Their shared files are registries (Global Constraints).

Nothing but Tasks 11 and 12 waits for #1092. If `feat-community-profiles` has not merged into `settings` when b5 is green, `feat-bio-editor` merges into `settings` after Task 13, and Tasks 11 and 12 land afterwards on a branch cut from `settings` (same task branches, the same gate); Task 12 then changes the parity rows and the checklist item it owns. If #1092 merges first, `feat-bio-editor` is updated from `settings` before b4, and Task 10 keeps the bio row a function of the page's scope so that Task 12 only adds the community arm.

## File structure

New:
- `crates/flaxative-core/src/chat/rich_field.rs`; `crates/flaxative-core/tests/{rich_field,bio_editor_ports,bio_editor,bio_editor_selector}.rs`
- `crates/flaxative-core/src/profile_edit/bio.rs`
- `crates/fluxer-devserver/tests/profile_bio.rs`; `fixtures/scenarios/{profile_bio.toml,profile_bio_plain.toml}`
- `crates/flaxative-ui/src/widgets/rich_field.rs`; `crates/flaxative-ui/tests/{rich_field,settings_profile_bio}.rs`
- `apps/flaxative/tests/bio_editor_acceptance.rs`
- `docs/acceptance/bio-editor.md`

---

### Bio editor 1: `flaxative-core` the rich field: spans, filling, the untrimmed conversion

**Depends on:** — · **Crates:** `flaxative-core` · spec §3.3, §5.2, §5.3, §8.1

**Files:**
- Create: `crates/flaxative-core/src/chat/rich_field.rs`, `crates/flaxative-core/tests/rich_field.rs`
- Modify: `chat/mod.rs` (`pub mod rich_field`), `chat/composer.rs` (the three helpers leave; it imports them), `chat/content.rs` (`convert_raw`), `README.md`

**Interfaces:**
- Consumes: `MentionSpan`, `MentionKind` (`composer.rs:102-126`), `ConvertRules`, `protected_len` (`content.rs:167`), `EmojiRef`, `Expressions::emoji_guild`, `selectors::profile::user_tag`.
- Produces:
```rust
// chat/rich_field.rs
#[derive(Clone, Default, PartialEq, Eq)]            // Debug: "RichField(<n> bytes, <m> spans)"
pub struct RichField { pub text: String, pub cursor: usize, pub mentions: Vec<MentionSpan> }
impl RichField {
    pub fn edited(&mut self, text: &str, cursor: usize);     // adjust_spans, cursor clamped to a boundary
    pub fn insert(&mut self, range: Range<usize>, insert: &str, kind: Option<MentionKind>); // cursor after it
    pub fn wire(&self, rules: &ConvertRules) -> String;      // content::convert_raw
    pub fn spans(&self) -> Vec<Range<usize>>;
}
pub struct Names<'a> {
    pub user: &'a dyn Fn(Snowflake) -> Option<String>,       // the tag, without '@'
    pub channel: &'a dyn Fn(Snowflake) -> Option<String>,    // the name, without '#'
    pub emoji: &'a dyn Fn(Snowflake) -> Option<(String, bool)>, // current name, animated
}
pub fn hydrate(wire: &str, names: &Names<'_>) -> RichField;  // cursor at the end
pub(crate) fn clamp_boundary(text: &str, at: usize) -> usize;
pub(crate) fn replace(text: &mut String, mentions: &mut Vec<MentionSpan>, range: Range<usize>, insert: &str, kind: Option<MentionKind>);
pub(crate) fn adjust_spans(mentions: &mut Vec<MentionSpan>, old: &str, new: &str);
// chat/content.rs
pub fn convert_raw(text: &str, spans: &[MentionSpan], rules: &ConvertRules) -> String;  // convert, untrimmed
```

- [ ] **Step 1: Failing tests** in `tests/rich_field.rs`:
  - `hydrate_table`: `<@1>` known → `@tag` with a `User` span; unknown → literal; `<#2>` known and named → `#name`; `<:wave:3>` and `<a:wave:3>` known → `:wave:` with `Emoji(Custom { animated })` taking the **current** name; unknown emoji → literal; `<@&4>` → literal (spec §5.2); two tokens in a row; a token between multi-byte characters (spans on character boundaries); a token inside `` `code` `` and inside a fence → literal; `<@99999999999999999999999>` (overflow) → literal.
  - `hydrate_then_wire_is_identity` (proptest, **Review Focus 2**): for wire text built from known tokens and text without `:` or `` ` ``, `hydrate(w, names).wire(&rules) == w`.
  - `hydrate_never_panics` (proptest over any `String`).
  - `spans_survive_any_edit_sequence` (proptest, **Review Focus 2**): after any sequence of `edited` (insert, delete, replace at random boundaries) and `insert`, spans are sorted, disjoint, inside the text, on boundaries, and each still covers `@…`, `#…` or `:…:`.
  - `an_edit_inside_a_span_drops_it`: deleting one character of `:wave:` leaves text and no span; `wire` then has no `<:wave:3>`.
  - `convert_raw_keeps_white_space`: `"  hi \n"` → `"  hi \n"`; `convert(..) == convert_raw(..).trim()` on the inputs of `chat_content.rs`.
  - `debug_hides_the_texts` (**Review Focus 6**).
- [ ] **Step 2: Run** `cargo test -p flaxative-core --test rich_field` → FAIL (module missing).
- [ ] **Step 3: Implement.** Move the helpers verbatim; `hydrate` scans left to right, skipping `protected_len` ranges.
- [ ] **Step 4: Run** the new tests and `--test chat_composer --test chat_content` → PASS, the latter two with no test edited (**Review Focus 4**); gate.
- [ ] **Step 5: Commit** `feat(core): a rich text field: spans, filling from wire text, untrimmed conversion`.

### Bio editor 2: `flaxative-core` emoji completion outside any channel

**Depends on:** — · **Crates:** `flaxative-core` · spec §3.4, §5.6

**Files:**
- Modify: `chat/autocomplete.rs`, `README.md`
- Test: `crates/flaxative-core/tests/chat_autocomplete.rs` (new tests appended)

**Interfaces:**
- Consumes: `detect`, `emoji`, `Sources`, `expressions::usable`.
- Produces:
```rust
/// Where emoji would be used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place { Channel(Snowflake), Anywhere }              // Anywhere: usable(app, emoji, None)
/// The `:query` before the cursor and the range a pick replaces; nothing for any other trigger.
pub fn emoji_trigger(text: &str, cursor: usize) -> Option<(String, Range<usize>)>;
/// The emoji section for `query` in `place`; empty when nothing matches.
pub fn emoji_results(app: &App, place: Place, query: &str) -> Vec<AutocompleteSection>;
pub(crate) fn usable_custom_emoji_anywhere(ctx: &ChatCtx<'_>, expressions: &Expressions, session: &Session) -> Vec<GuildEmoji>;
impl AutocompleteState {
    /// Follows the trigger text: a new trigger selects the first result and clears `dismissed`.
    pub fn follow(&mut self, trigger: Option<Trigger>);
}
```
  `emoji(sources, channel_id, q)` becomes `emoji(sources, place, q)`; its one caller passes `Place::Channel`.

- [ ] **Step 1: Failing tests:** `emoji_trigger_only` (`:sm` → `"sm"` and its range; `:s`, `@a`, `#a`, `/gif x`, `+:sm` → `None`; mid-word `a:sm` → `None`); `anywhere_without_global_expressions_is_unicode_only`; `anywhere_with_global_expressions_has_every_guilds_emoji` (two guilds, both offered, frecency first); `each_preference_switch_removes_its_kind`; `at_most_ten`; `follow_resets_selection_and_dismissal`; `channel_results_are_unchanged` (the existing emoji tests untouched).
- [ ] **Step 2–4:** FAIL → implement → PASS → gate.
- [ ] **Step 5: Commit** `feat(core): emoji completion outside any channel`.

### Bio editor 3: `fluxer-devserver` the bio's emoji rewriting

**Depends on:** — · **Crates:** `fluxer-devserver` (and `fixtures/scenarios/`) · spec §3.6, §6, §9.3

**Files:**
- Create: `crates/fluxer-devserver/tests/profile_bio.rs`, `fixtures/scenarios/{profile_bio.toml,profile_bio_plain.toml}`
- Modify: `crates/fluxer-devserver/src/profile_edit.rs` (the module doc drops "emoji rewriting of the bio … not served"), `README.md`

**Interfaces:**
- Produces:
```rust
/// `sanitizeCustomEmojis` with no guild (`fork:fluxer_api/src/api/utils/EmojiUtils.ts:43-74, 183-196`).
pub(crate) fn rewrite_bio_emoji(bio: &str, known: &dyn Fn(u64) -> bool, global_expressions: bool) -> String;
```
  Scenario `profile_bio`: the `profile` scenario plus one guild with emoji `wave` (still) and `party` (animated), a friend, a named channel, and `feature_global_expressions = 1`; `profile_bio_plain`: the same without the limit.

- [ ] **Step 1: Failing tests:** `rewriting_table` (known and granted → kept; known and not granted → `:name:`; unknown → `:name:` in both; `<a:…>` the same; inside `` `…` `` and a fence → kept; two in a row); `patch_answers_the_rewritten_bio` and `user_update_carries_it`; `member_bio_is_stored_as_sent` (only where the member route already takes `bio`; skipped with a note until #1092); `length_is_checked_before_rewriting` (as the server, `UserAccountProfileService.ts:146-162`).
- [ ] **Step 2–4:** FAIL → implement → PASS → gate.
- [ ] **Step 5: Commit** `feat(devserver): the bio's custom emoji rewriting`.

### Bio editor 4: `flaxative-core` the editor's types, actions and ports (interfaces first)

**Depends on:** 1 · **Crates:** `flaxative-core` · spec §8.1, §8.2

**Files:**
- Create: `crates/flaxative-core/src/profile_edit/bio.rs`, `crates/flaxative-core/tests/bio_editor_ports.rs`
- Modify: `profile_edit/mod.rs` (`pub mod bio`, `ProfileEdit.bio`, `ProfileAction::Bio`, `reduce`'s new input and its call of `bio::reduce` and `bio::sync`, both stubs), `app.rs:1004` (builds `bio::Env`), `selectors/profile_edit.rs` (`BioEditorModel`, a stub `bio_editor` returning the plain page's text), `README.md`

**Interfaces:**
- Produces:
```rust
// profile_edit/bio.rs
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum BioOwner { #[default] Global, Community(Snowflake) }
#[derive(Clone, Default, PartialEq, Eq)]                    // Debug: lengths
pub struct BioEditor {
    pub owner: BioOwner,
    pub field: RichField,
    wire: String,
    pub autocomplete: AutocompleteState,
    pub too_long: bool,
}
#[derive(Clone, PartialEq, Eq)]                             // Debug: lengths
pub enum BioAction {
    Edited { text: String, cursor: usize },
    Autocomplete(AutocompleteAction),
    Emoji(EmojiRef),
    DismissTooLong,
}
pub struct Env<'a> { pub users: &'a Users, pub channels: &'a Channels, pub guilds: &'a Guilds,
                     pub expressions: &'a Expressions, pub settings: &'a ChatSettings }
pub(crate) fn reduce(state: &mut ProfileEdit, action: &BioAction, session: &Session, env: &Env<'_>);  // stub
pub(crate) fn sync(state: &mut ProfileEdit, session: &Session, env: &Env<'_>);                        // stub
pub const TOO_LONG_TITLE: &str = "About me is too long";
pub const TOO_LONG_BODY: &str = "Shorten your about me and try again.";
// selectors/profile_edit.rs
#[derive(Clone, Default, PartialEq, Eq)]                    // Debug: lengths
pub struct BioEditorModel {
    pub text: String, pub cursor: usize, pub spans: Vec<Range<usize>>,
    pub length: usize, pub max: usize,
    pub placeholder: String,
    pub disabled: bool, pub dimmed: bool,
    pub error: Option<String>,
    pub autocomplete: Option<AutocompleteModel>,
    pub too_long: bool,
}
pub fn bio_editor(app: &App) -> BioEditorModel;
pub fn characters_left(left: usize) -> String;              // "{n} characters left" / "1 character left"
```

- [ ] **Step 1: Failing tests** in `tests/bio_editor_ports.rs`: `debug_hides_the_texts` (a marked bio through `{:?}` of `BioEditor`, `BioAction::Edited`, `BioEditorModel`, `ProfileAction::Bio`, `ProfileEdit`; **Review Focus 6**); `the_stub_changes_nothing` (every `BioAction` leaves `ProfileEdit` equal); `characters_left_plural`; `the_stub_model_is_the_page` (`bio_editor(app).text == page(app).bio`, `max == limits.bio_max`).
- [ ] **Step 2–4:** FAIL → implement the types and stubs → PASS; every existing profile test (`profile_form`, `profile_guard`, `profile_ports`, …) passes unchanged; gate.
- [ ] **Step 5: Commit** `feat(core): the bio editor's types and actions`.

### Bio editor 5: `flaxative-core` the editor's reducer: the invariant, the limit, completion, picks

**Depends on:** 2, 4 · **Crates:** `flaxative-core` · spec §5.1–§5.6, §5.10

**Files:**
- Modify: `profile_edit/bio.rs`, `profile_edit/form.rs` (a `pub(super) fn set_bio(state, wire, session)` that is `on_edit(ProfileField::Bio)`'s body for one field, used by both), `README.md`
- Test: `crates/flaxative-core/tests/bio_editor.rs`

**Interfaces:**
- Consumes: `RichField`, `hydrate`, `Names`, `convert_raw` (Task 1); `emoji_trigger`, `emoji_results`, `Place::Anywhere`, `AutocompleteState::follow`, `usable_custom_emoji_anywhere`, `insertion` (Task 2); `limits`, `cut_utf16`, `FieldErrors::clear`.
- Produces: the bodies of `bio::reduce` and `bio::sync`, and
```rust
impl BioEditor { pub fn wire(&self) -> &str; }
pub(crate) fn limit(state: &ProfileEdit, session: &Session) -> usize;     // bio_max (Task 11: min(.., 320) in a community)
pub(crate) fn rules(session: &Session, env: &Env<'_>) -> ConvertRules;    // anywhere-usable custom emoji, no emoticons
```

- [ ] **Step 1: Failing tests:**
  - `filling_never_touches_the_draft` (**Review Focus 1**): a server bio of `:smile: <@&4> <@999> <:wave:3>` → opening the tab leaves `dirty == false`, the draft bio byte-identical, the field showing `:smile: <@&4> <@999> :wave:`.
  - `editor_wire_equals_draft_bio` (proptest, **Review Focus 1**): over sequences of `Edited`, `Emoji`, `Autocomplete`, `ProfileField::Bio`, `Reset`, `Save` with its `ProfileSaved`, a `USER_UPDATE`, `OpenSettings`/`CloseSettings`, after every step `editor.wire() ==` the form's draft bio (the session user's bio without a form).
  - `an_edit_writes_the_wire_text`: typing after a filled `:wave:` → the draft holds `<:wave:3>` and the typed text; `dirty`; typing it back → clean.
  - `refilled_when_the_draft_changes_from_outside`: Reset, `ProfileSaved` with a rewritten bio (`:wave:` literal), `USER_UPDATE` on a clean form, `ProfileField::Bio` → the field shows the new bio by name, cursor at the end, popup closed, `too_long` false.
  - `a_dirty_form_is_not_refilled_by_user_update` (the rebase keeps the edited bio).
  - `typing_at_the_limit_changes_nothing`; `a_paste_is_cut_in_wire_units` (limit 20, text `:wave:` (wire 11 units) + paste of 20 → 9 kept); `a_cut_never_splits_a_character` (astral characters count 2).
  - `a_pick_that_does_not_fit_raises_the_alert` (from `Emoji` and from `Autocomplete(Select)`): nothing inserted, `too_long`; `DismissTooLong` clears it; an edit clears it.
  - `no_sequence_passes_the_limit` (proptest, **Review Focus 3**).
  - `popup_follows_the_text`: `:sm` opens it; Up and Down wrap over the result count; `Select(1)` replaces `:sm` with the emoji and closes; `Dismiss` holds until the trigger text changes; `@a` and `#a` open nothing.
  - `picked_emoji_forms`: Unicode → its characters, no span; custom → `:name:` with a span and `<:name:id>` (or `<a:…>`) in the draft; inserted at the cursor, cursor after it.
  - `typed_shortcode_converts_by_usability`: `:wave:` typed → `<:wave:3>` with global expressions, literal without; `:smile:` → the Unicode emoji in both; `:)` stays (no emoticons).
  - `the_bio_error_clears_on_an_edit`; `edits_are_ignored_while_logged_out`.
- [ ] **Step 2: Run** → FAIL.
- [ ] **Step 3: Implement** `sync` first (owner `Global`, the target bio, refill when it differs), then `reduce` (Decision 7 for the cut).
- [ ] **Step 4: Run** → PASS, with `profile_form`, `profile_guard` unchanged; gate.
- [ ] **Step 5: Commit** `feat(core): the bio editor: filling, the limit, emoji completion and picks`.

### Bio editor 6: `flaxative-core` the selector

**Depends on:** 2, 4 · **Crates:** `flaxative-core` · spec §8.2, §5.10

**Files:**
- Modify: `selectors/profile_edit.rs`, `README.md`
- Test: `crates/flaxative-core/tests/bio_editor_selector.rs`

**Interfaces:**
- Consumes: `ProfileEdit.bio` (Task 4), `emoji_results` (Task 2), `selectors::composer`'s way of building an `AutocompleteModel` from sections and a selection.
- Produces: the body of `bio_editor`. `ProfilePage.{bio, bio_length}` keep their values.

- [ ] **Step 1: Failing tests** (states built by hand on `ProfileEdit.bio`, so the task does not wait for Task 5): `model_of_a_filled_editor` (text, cursor, spans, `length` in UTF-16 units of the wire text, `max`); `placeholder_is_the_long_one`; `disabled_when_locked` (each `gates` case); `error_is_the_bio_refusal`; `popup_model` (sections, the selected index clamped, `None` when dismissed, when there are no results, and when disabled); `too_long_passes_through`; `logged_out_is_empty`.
- [ ] **Step 2–4:** FAIL → implement → PASS → gate.
- [ ] **Step 5: Commit** `feat(core): the bio editor's selector`.

### Bio editor 7: `flaxative-ui` the text area for a form: `Mirror`, metrics, keys, the bio flavour

**Depends on:** — · **Crates:** `flaxative-ui` · spec §5.7, §5.9, finding 3

**Files:**
- Modify: `widgets/composer.rs` (`Mirror` arrives, `Metrics`, `KeyContext.form`, `Wrap::Underline`'s key, `with_placeholder`'s wrap), `screens/main/composer/mod.rs` (`Mirror` leaves; passes `Metrics::CHAT`), `screens/main/composer/highlighter.rs` (`Settings.flavor`), `README.md`
- Test: `crates/flaxative-ui/tests/composer.rs` (new tests appended; if `Mirror` has unit tests in the screen's module they move with it)

**Interfaces:**
- Produces:
```rust
// widgets/composer.rs
pub struct Mirror { /* as today */ }                         // new, sync, text, move_cursor, expect_change, perform, wrap, delete_word, paste, key_context: pub
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Metrics { pub size: f32, pub line_height: f32, pub padding_y: f32, pub wrap_placeholder: bool }
impl Metrics { pub const CHAT: Self; pub const FORM: Self; } // FORM: 14, 20, 10, true
pub struct KeyContext { /* … */ pub form: bool }             // Enter is a new line, no Send, no EditLast, Ctrl+U underlines, Ctrl+I always wraps, paste is text
pub fn text_area<'a, H>(id: &'static str, content: &'a Content, ctx: KeyContext, read_only: bool, metrics: Metrics, highlight: Highlight<H>) -> TextEditor<'a, H, Message, Theme>;
// highlighter.rs
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Flavor { #[default] Message, Bio }                  // Bio: no heading, subtext or code-fence look
pub struct Settings { pub mentions: Vec<(usize, Range<usize>)>, pub flavor: Flavor }
```

- [ ] **Step 1: Failing tests:** `form_keys` (each row of spec §5.7: Enter → `Binding::Enter`; Enter with the popup → `PopupSelect`; Up in an empty form field → the editor's move, never `EditLast`; Ctrl+U → `Wrap(Underline)`; Ctrl+I in a blank form field → `Wrap(Italic)`; Ctrl+V → the editor's paste, not `Key::Paste`; Escape → `Key::Escape`; Ctrl+Backspace → `DeleteWordBackward`); `chat_keys_are_unchanged` (Ctrl+U in the chat context still not a wrap; the existing key tests untouched); `bio_flavor_formats` (`# x`, `-# x` and a fence are plain; `**x**`, `*x*`, `` `x` ``, a link and a span keep their formats); `form_metrics`.
- [ ] **Step 2–4:** FAIL → implement → PASS; `tests/composer.rs`, `composer_focus.rs`, `composer_placeholder.rs`, `side_panel_composer.rs`, `forum_composer.rs` pass with no test edited (**Review Focus 4**); gate. Report: no scene added, none expected to change.
- [ ] **Step 5: Commit** `refactor(ui): the composer's text area serves a form field`.

### Bio editor 8: `flaxative-ui` the picker's pick-one mode has an owner

**Depends on:** — · **Crates:** `flaxative-ui` · spec §5.5, finding 4

**Files:**
- Modify: `screens/main/expressions/mod.rs` (`Open.pick_one: Option<PickOwner>`, `open_pick_one(owner, anchor, app)`, `take_picked`, the Shift rule, `shown`), `screens/main/mod.rs` (the custom status modal's calls name their owner; its "close with the modal" rule is for its owner only), `README.md`
- Test: `crates/flaxative-ui/tests/expression_picker.rs`

**Interfaces:**
- Produces:
```rust
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PickOwner { CustomStatus, Bio }
impl State {
    pub fn open_pick_one(&mut self, owner: PickOwner, anchor: Rectangle, app: &App);
    pub fn pick_owner(&self) -> Option<PickOwner>;           // pick_one() stays: pick_owner().is_some()
    pub fn take_picked(&mut self) -> Option<(PickOwner, EmojiRef)>;
}
```
  Owner `Bio`: a pick with Shift held leaves the picker open (`take_picked` still answers); `shown` only while `app.ui.settings == Some(SettingsTab::MyProfile)`.

- [ ] **Step 1: Failing tests:** `bio_pick_is_taken_with_its_owner`; `bio_pick_with_shift_keeps_the_picker_open`; `custom_status_pick_closes_even_with_shift` (as today); `a_locked_cell_picks_nothing`; `bio_picker_is_shown_only_on_the_profile_tab`; `pick_one_shows_the_emoji_tab_only` for both owners; `closing_the_status_modal_leaves_a_bio_picker_alone`.
- [ ] **Step 2–4:** FAIL → implement → PASS; the custom status tests pass unchanged (**Review Focus 4**); gate. Report: no scene added, none expected to change.
- [ ] **Step 5: Commit** `refactor(ui): the emoji picker's pick-one mode names its owner`.

### Bio editor 9: `flaxative-ui` the rich form field

**Depends on:** 4, 7 · **Crates:** `flaxative-ui` · spec §3.1, §5.4, §5.6, §8.3, §9.2

**Files:**
- Create: `crates/flaxative-ui/src/widgets/rich_field.rs`, `crates/flaxative-ui/tests/rich_field.rs`
- Modify: `widgets/mod.rs`, `README.md`

**Interfaces:**
- Consumes: `BioEditorModel`, `characters_left` (Task 4); `Mirror`, `Metrics::FORM`, `KeyContext`, `text_area`, `with_placeholder`, `highlighter` with `Flavor::Bio` (Task 7); `composer::autocomplete::view`; `IconName::Smiley`; `widgets::tooltip::tooltip_for`.
- Produces:
```rust
pub const EDITOR_ID: &str = "rich-field";
pub const OPEN_EMOJI_PICKER: &str = "Open emoji picker";
#[derive(Clone, Debug, Default)]
pub struct State { /* a Mirror */ }
impl State {
    pub fn sync(&mut self, model: &BioEditorModel);          // the store's text, unless it echoes what was typed
    pub fn expect_store_change(&mut self);                    // before a pick
}
#[derive(Clone, Debug, PartialEq)]
pub enum Message { Edit(text_editor::Action), Key(Key), Select(usize), EmojiButton(Rectangle) }
/// What the owner does with a message.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome { Nothing, Edited { text: String, cursor: usize }, Autocomplete(AutocompleteAction), OpenPicker(Rectangle) }
pub fn update(state: &mut State, message: Message, model: &BioEditorModel) -> Outcome;
pub struct Texts<'a> { pub label: &'a str, pub description: &'a str }
/// The label, the bordered field (input, emoji button, counter), the error, the description.
pub fn view<'a>(app: &'a App, state: &'a State, model: &BioEditorModel, texts: Texts<'a>, picker_open: bool, media: Option<&'a media::State>) -> Element<'a, Message>;
/// The completion popup for the caller to place above the field (`None` when closed).
pub fn popup<'a>(app: &'a App, model: &BioEditorModel, media: Option<&'a media::State>) -> Option<Element<'a, Message>>;
```
  `view` stacks the popup above the wrapper itself when the caller has no layer for it; Task 10 decides by its layout test.

- [ ] **Step 1: Failing tests** (placed bounds through the test harness, as `settings_profile.rs` does): `layout` (the emoji button's 32 px square at the wrapper's top right inside the border and the 10 × 12 padding; the counter centred under it; the input 100 px high starting 16 px from the left; the description 8 px under the wrapper); `counter_colour_at_50_and_49`; `counter_tooltip` (`characters_left`); `typing_reports_edited` (one `Outcome::Edited` per change, none for an unchanged echo); `a_store_cut_puts_the_stores_text_back` (`sync` with a shorter text than typed replaces the box); `keys_with_the_popup` (Up, Down, Enter, Tab → `Autocomplete(..)`; Escape → `Autocomplete(Dismiss)`; without the popup Escape → `Nothing`); `wrap_keys_change_the_text`; `emoji_button_reports_its_bounds`; `emoji_button_is_lit_while_the_picker_is_open`; `disabled_takes_no_input_and_no_button` and `dimmed_is_half_opacity`; `error_border_and_text`; `placeholder_wraps_and_shows_only_when_empty`; `spans_are_in_the_link_colour` (the highlighter's settings carry `model.spans`).
- [ ] **Step 2–4:** FAIL → implement → PASS → gate. No scene in this task (the field is drawn by Task 10's scenes).
- [ ] **Step 5: Commit** `feat(ui): a rich form field with emoji completion, an emoji button and a counter`.

### Bio editor 10: `flaxative-ui` Settings → Profile: the bio row, the picker over the settings, the alert

**Depends on:** 5, 6, 8, 9 · **Crates:** `flaxative-ui` · spec §5.4, §5.5, §5.8, §8.3, §11, §12

**Files:**
- Create: `crates/flaxative-ui/tests/settings_profile_bio.rs`
- Modify: `screens/settings/profile.rs` (`State.bio: rich_field::State`, `Message::Bio(rich_field::Message)` and `Message::BioTooLongDismissed`, `Outcome::BioPicker(Rectangle)`, `bio_row` on the field, `sync`, `over` for the alert, `takes_escape`/`escape`), `screens/settings/mod.rs` (passes the outcome on), `app.rs` (the settings branch of the view draws `expressions::over`; `settings_outcome` opens the picker with `PickOwner::Bio`; the picker closes when the bio page is left; focus returns to `rich_field::EDITOR_ID` after a pick), `screens/main/mod.rs` (the `Bio` owner's pick becomes `ProfileAction::Bio(BioAction::Emoji(..))`), `screens/main/media.rs` if the picker's and the popup's pictures are not already wanted while the settings show, `screens/settings/search_keywords.rs` (Decision 12), `README.md`, `CHANGELOG.md`
- Test: `tests/settings_profile.rs` (the bio tests move to the new file; `typing_edits_the_draft_and_sends_nothing` and `counter_counts_utf16` keep their meaning), `tests/settings_search.rs`, `tests/screenshots.rs`, `tests/screenshot_suite.rs`, `docs/screenshots/README.md`

**Interfaces:**
- Consumes: `bio_editor`, `BioAction`, `TOO_LONG_TITLE`, `TOO_LONG_BODY` (Tasks 4–6); `PickOwner::Bio`, `open_pick_one`, `take_picked` (Task 8); `rich_field` (Task 9).
- Produces: nothing other tasks build on, except that `bio_row` takes the model and the texts as arguments (Task 12 adds the community's).

- [ ] **Step 1: Failing tests** in `tests/settings_profile_bio.rs`:
  - `typing_sends_bio_edited_and_nothing_else` (one `ProfileAction::Bio(Edited)`, no request before Save); `counter_counts_wire_units` (a custom emoji by name counts as its wire form; `counter_counts_utf16`'s case still holds).
  - `emoji_button_opens_the_picker_for_the_bio` (`Outcome::BioPicker(bounds)`; the shell opens with `PickOwner::Bio`, the emoji tab only); `a_pick_inserts_and_returns_focus`; `shift_pick_keeps_the_picker`.
  - `bio_picker_closes_with_its_page` (**Review Focus 5**): a tab switch, closing the settings, a logout and an account switch each close it.
  - `escape_order_on_the_profile_page` (**Review Focus 5**): popup, picker, alert, then the crop step, the refused-picture alert, the settings.
  - `too_long_alert_texts_and_dismissal`.
  - `the_popup_is_above_the_field_with_its_width`; `picker_and_popup_pictures_are_wanted`.
  - `locked_form_disables_the_field`; `the_bio_error_shows_under_the_field`.
  - `reset_refills_the_field` (the box shows the saved bio by name after Reset).
  - `rows_in_the_originals_order` (the existing test) still passes: the row is where it was.
  - `tests/settings_search.rs`: "bio", "about", "biography", "description" and "about me" each find the row.
- [ ] **Step 2: Scenes** (spec §11): `settings_profile_bio` (+ `light_`), `settings_profile_bio_autocomplete`, `settings_profile_bio_picker` (+ `light_`), `settings_profile_bio_picker_locked`, `settings_profile_bio_too_long`, `settings_profile_bio_near_limit`, `settings_profile_bio_error`, on the `profile_bio` and `profile_bio_plain` scenarios' data (Task 3; the scenes build their `App` from fixtures as the existing ones do).
- [ ] **Step 3–5:** FAIL → implement → PASS → gate. Report the nine new scene names and the list of redrawn ones (Global Constraints), saying for each of the name-style and community-tag scenes whether the row is in its frame.
- [ ] **Step 6: Commit** `feat(ui): "About me" is a rich field with emoji completion and the emoji picker`; CHANGELOG Highlights: "About me in Settings → Profile highlights Markdown as you type, completes emoji after a colon and has an emoji button, as in the web app (#1098)".

### Bio editor 11: `flaxative-core` the community bio

**Depends on:** 5, 6, and **`feat-community-profiles` (#1092) merged into `settings`, with this work's branch updated from it.** Do not start before. · **Crates:** `flaxative-core` · spec §5.11

**Files:**
- Modify: `profile_edit/bio.rs` (`sync` reads the profile scope; `limit`; the write goes to the scope's form), `selectors/profile_edit.rs` (`bio_editor` in a community scope: placeholder, `disabled`, `dimmed`), `README.md`
- Test: `crates/flaxative-core/tests/bio_editor.rs`, `bio_editor_selector.rs` (new tests appended)

**Interfaces:**
- Consumes: #1092's `ProfileScope`, `CommunityEdit`, `CommunityField::Bio`, `limits::per_guild_profiles` (its plan, Tasks 4–7; re-read them as merged).
- Produces: `BioOwner::Community(guild)` live; `limit` = `min(bio_max, 320)` there.

- [ ] **Step 1: Failing tests:** `owner_follows_the_scope` (a scope change refills from the community draft, the popup closed); `a_community_edit_writes_the_community_draft_only` (the global draft untouched, and the reverse); `community_limit_is_320`; `editor_wire_equals_draft_bio` extended with scope changes, the community load's answer and its save; `community_placeholder_is_the_global_bio_by_name` (else the long one); `disabled_and_dimmed_without_per_guild_profiles`; `no_edit_while_the_community_loads`; `usability_is_outside_any_channel_in_a_community_too` (Q2).
- [ ] **Step 2–4:** FAIL → implement → PASS; #1092's `community_profile_*` tests pass unchanged; gate.
- [ ] **Step 5: Commit** `feat(core): the bio editor edits the community bio`.

### Bio editor 12: `flaxative-ui` the community form's bio row

**Depends on:** 10, 11 · **Crates:** `flaxative-ui` · spec §5.11, §11

**Files:**
- Modify: `screens/settings/profile.rs` (the community form's bio row is the rich field), `README.md`, `CHANGELOG.md`
- Test: `tests/settings_profile_community.rs` (#1092's file), `tests/screenshots.rs`, `tests/screenshot_suite.rs`, `docs/screenshots/README.md`

- [ ] **Step 1: Failing tests:** `community_bio_is_the_rich_field` (the emoji button and the counter against 320); `a_scope_change_closes_the_bio_picker`; `not_enabled_greys_the_field` (half opacity, no input, the button inert); `the_placeholder_is_the_global_bio`.
- [ ] **Step 2: Scenes:** `settings_profile_community_bio`, `settings_profile_community_bio_placeholder`. #1092's community scenes that show the row are redrawn; the task lists them.
- [ ] **Step 3–5:** FAIL → implement → PASS → gate. Report the new and redrawn scene names.
- [ ] **Step 6: Commit** `feat(ui): the community bio uses the rich field`; CHANGELOG Other: "A community profile's About me has the same Markdown highlighting, emoji completion and emoji button as the global one (#1098)".

### Bio editor 13: the acceptance test, the checklist and parity

**Depends on:** 1–10 (11 and 12 may follow it; see the waves) · **Crates:** `apps/flaxative` (tests), docs

**Files:**
- Create: `apps/flaxative/tests/bio_editor_acceptance.rs` (`devserver` feature, the pattern of `profile_edit_acceptance.rs`), `docs/acceptance/bio-editor.md` (spec §2's items as Charles's steps, each with what to look for; item 5 in both forms, with how to tell which his instance is)
- Modify: `docs/parity/profile.md` (row 16 and D4, spec §12), `docs/parity/settings.toml` (`profile-bio`'s note), `docs/superpowers/specs/2026-11-20-fluxer-native-profile-design.md` (§13 D4 and §17 Q5: "Superseded 2026-12-06 by the bio editor design"), the community profiles spec §15 Q12 once it is on the branch (the same line)

- [ ] **Step 1: Failing test**, one scenario run per case, from user actions to the devserver's state and back:
  - `markdown_and_emoji_round_trip` (`profile_bio`): type Markdown, complete `:wa` to the guild's emoji, pick a Unicode emoji, Save → the devserver holds `<:wave:…>` and the characters; the field shows them by name after the answer.
  - `without_global_expressions_custom_emoji_are_rewritten` (`profile_bio_plain`): a raw `<:wave:…>` typed and saved comes back as `:wave:` and the field shows that; the popup offers Unicode only.
  - `a_bio_from_elsewhere_keeps_its_mentions`: the scenario's saved bio with `<@friend>` and `<#channel>` shows by name; an added word and Save leave both tokens in the devserver's bio.
  - `another_field_saved_leaves_the_bio_alone` (**Review Focus 1**): change the pronouns only → the request has no `bio` member.
  - `the_limit_holds_end_to_end`: at `bio_max` the devserver never answers `CONTENT_EXCEEDS_MAX_LENGTH`.
  - `the_log_holds_no_bio_text` (**Review Focus 6**): the captured log of the whole run contains neither the marked bio nor its wire form.
- [ ] **Step 2:** Walk the checklist against the tests: each item names the test that covers it or says "Charles only" (items 5 and 6 on the real instance, the look of item 1).
- [ ] **Step 3:** Parity and the superseded lines; `grep -rn "plain text" docs/parity/profile.md docs/parity/settings.toml | grep -i bio` returns nothing.
- [ ] **Step 4:** Gate (`cargo xtask parity-check` is part of it).
- [ ] **Step 5: Commit** `docs: bio editor acceptance checklist and parity`. The main session comments on #1098 with the links; it also opens the follow-up issue of spec Q13 (label `follow-up`).

---

## Self-review notes

- Spec coverage: §0 findings → Tasks 2 (1, 2), 7 (3), 8 (4), 10 (5), 3 (6); §1 → 5, 9, 10; §2 → 13; §3 values → Global Constraints and Tasks 1, 2, 9; §4 inventory → the Files lists; §5.1 → 4, 5; §5.2 → 1; §5.3 → 1, 5; §5.4 → 5, 9, 10; §5.5 → 8, 10; §5.6 → 2, 5, 6, 9; §5.7 → 7; §5.8 → 10; §5.9 → 7; §5.10 → 6, 9, 10; §5.11 → 11, 12; §6 → 3; §7 → Global Constraints, 1, 4, 13; §8.1 → 1, 4, 5; §8.2 → 4, 6; §8.3 → 9, 10; §9 → Global Constraints, 3, 9; §10 → each task's tests; §11 → 10, 12; §12 → 10 (search keywords), 13; §13 deviations → 5 (limit), 7 (keys), 8 and 10 (picker), 13 (parity text).
- Names used across tasks: `RichField`, `Names`, `hydrate`, `convert_raw`, `Place`, `emoji_trigger`, `emoji_results`, `AutocompleteState::follow`, `BioOwner`, `BioEditor`, `BioAction`, `bio::Env`, `bio::sync`, `ProfileAction::Bio`, `BioEditorModel`, `bio_editor`, `characters_left`, `Mirror`, `Metrics`, `KeyContext.form`, `Flavor::Bio`, `PickOwner`, `rich_field::{State, Message, Outcome, Texts, EDITOR_ID}`, `Outcome::BioPicker`, `BIO_EDITOR_SCREENS`.
- No task touches `fluxer-proto`, `fluxer-api`, `fluxer-gateway` or the runtime: the bio is one string in requests that exist.
- Two crates are touched by one task only where the plan says so: Task 4 (`flaxative-core` alone; the UI keeps compiling because `ProfileField::Bio` stays), Task 10 (`flaxative-ui` alone). Tasks 11 and 12 split the community work by crate.
