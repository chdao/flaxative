# Interface Language and Spellcheck Implementation Plan (sub-project 17)

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The client speaks the language the user chooses among the original's 44 locales, with the original's translations; dates, times, numbers and lists follow the regional format; the composer marks misspelled words and offers corrections from the original's Hunspell dictionaries. In English nothing changes, and a test proves it.

**Architecture:**
- `flaxative-i18n` (new, no I/O): `msg!`, `t`, `tc`, `tf!`, `t_rich`; the locale list and its rules; catalogues vendored as trimmed PO files, compiled by `build.rs` and embedded; a small ICU MessageFormat formatter; the active language (process-wide, set only by the app) and a thread override for tests; a pseudo-locale.
- `xtask`: `i18n extract | sync | check | ledger | coverage`.
- `fluxer-proto`: the account's `locale` and `regional_format`; the synced block 101 (spellcheck).
- `flaxative-core`: the machine's language and its rules; formats by locale (ICU4X); spellcheck settings; every string marked and translated.
- `flaxative-ui`: the Language page's pickers; script fonts; the text ledger; every string marked and translated; the squiggle layer, the composer's context menu, the spellcheck settings.
- `flaxative-spell` (new, no I/O): `spellbook` behind `Dictionary`/`Checker`, word finding, language detection, the table of 39 dictionaries.
- `flaxative-platform`, `apps/flaxative`: the system's locale, applying the language, the dictionary store and `spell_rt`.

**Tech Stack:** Rust 1.98, iced 0.14, tokio, as before. **New dependencies**, each added by the task that names it, at the current release, pinned in the workspace manifest, with `cargo deny` green: `icu_plurals` (Task 2); `icu_decimal`, `icu_datetime`, `icu_list`, `icu_collator` (Task 7); `sys-locale` as a direct dependency (Task 8; already in `Cargo.lock`); `spellbook` and `whatlang` (Task 29). `zstd` (already a workspace dependency) is used by `flaxative-i18n`. A task that finds it needs anything else stops and asks.

**Spec:** `docs/superpowers/specs/2026-12-06-flaxative-i18n-design.md` (cited as *spec §n*; its decisions as *D1–D16*). The original is Charles's fork at `92fbde20e`, read only (*original*; `fork:` paths start at its root, others under `fork:fluxer_app/src/features/`). The agent contract is `CLAUDE.md`.

## Global Constraints

- **Tracking issue: #1240.** Every commit carries `Refs #1240` and its task issue. Task issues: label `task`, milestone of sub-project 17, title `i18n <N>: <name>`, body linking #1240 and this plan, created before the task starts. Commit trailer: `Co-Authored-By: Claude <the implementing model> <noreply@anthropic.com>`.
- **`CLAUDE.md` applies in full**, in particular:
  - `flaxative-core` has no I/O, no clock and no randomness. `flaxative-ui` gains exactly one I/O path, the `spell::Speller` service of Task 31, written into `CLAUDE.md` by that task.
  - **Server data and catalogue data never panic the client.** A translation that does not parse shows the English source.
  - Agents commit on their own branch only: no push, no merge, no PR, no CI dispatch, no issue comments.
  - Nothing on Charles's desktop: every `cargo` command outside `cargo xtask ci` runs under `dbus-run-session` with `FLUXER_GAMES_FORBID=1 FLUXER_OVERLAY_FORBID=1 FLUXER_CAMERA_FORBID=1 FLUXER_KWIN_FORBID=1 FLUXER_NO_DESKTOP_NOTIFICATIONS=1`.
- **No network in tests.** No test contacts `fluxerstatic.com`, an instance or any other host; the dictionary store is tested against a server on `127.0.0.1`. Never contact `fluxer.forked.io`.
- **English does not move (spec §10).** Through Tasks 11–28:
  - no file under `fixtures/golden/` or `fixtures/golden-text/` changes (`git diff --name-only origin/feat-i18n -- fixtures/golden fixtures/golden-text` lists added files only);
  - no existing test is edited, except a call of a former `const fn` in a `const` context; a task that believes a test must change stops and reports it;
  - a string whose ICU form would write different English keeps today's text and gets a `parity` issue (spec §5.3).
- **Catalogue files belong to the main session.** A task never runs `cargo xtask i18n extract` or `sync` and never edits `crates/flaxative-i18n/locales/` (except Tasks 1, 3 and 35–38, which say so). The main session runs both when a wave closes and commits the result on `feat-i18n`. The fork's checkout is passed to `sync --from`; no path to it is written in a file.
- **The source ratchet.** `tools/i18n/unmigrated.toml` (per file, the number of unmarked text-like literals) only goes down. A migration task ends with its files absent from it. A literal that is not shown to the user (a log line, a key, a protocol word, a font or time-zone name) goes in `tools/i18n/not-text.toml` with a one-word reason, not in `msg!`.
- **Goldens are never rendered on the host.** A UI task writes its scenes (code in `crates/flaxative-ui/tests/screenshots.rs`, its const and suite test in `screenshot_suite.rs`, a row each in `docs/screenshots/README.md`) and lists the new scene names in its report. The main session draws the PNGs in the CI image on lavapipe and commits them, with their copies in `docs/screenshots/`. Because comparison tolerates 0.5 % of pixels, every scene has a behaviour test beside it.
- **The gate, per task:** `cargo xtask ci` green locally (it includes `cargo xtask i18n check` and `cargo xtask i18n ledger` from Tasks 3 and 4 on), plus `cargo clippy --workspace --all-targets --target x86_64-pc-windows-gnu -- -D warnings` for code compiled on Windows.
- **Resource rules for agents:** at most **4 compiling agents across all workflows**, each with `CARGO_BUILD_JOBS=6 CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_INCREMENTAL=0` and its own target directory, deleted at merge. Check free memory (≥ 20 GB) and disk (≥ 300 GB) before a wave. No binaries, dictionaries or large logs in `/tmp`.
- **Repository and branching:** the main session cuts **`feat-i18n`** from `origin/settings` and pushes it before Task 1. Task branches `i18n-<N>-<slug>` from `origin/feat-i18n`, one worktree each, as `CLAUDE.md` describes. The main session reviews each branch, runs the gate and merges it into `feat-i18n` (`--no-ff`). Never `git stash`; never merge your own branch.
- **`feat-i18n` is merged into `settings` at the close of every wave** (Decision 3), so that a branch touching some 400 files never drifts from the other sub-projects' work.
- **Registries are append-only; registration files take short additions and conflicts keep both sides:** `Effect`, `CoreEvent`, `UserAction`, `MachineSettings`, `lib.rs`/`mod.rs`, READMEs, `tests/{screenshots.rs,screenshot_suite.rs}`, `docs/parity/*`, `tools/i18n/*.toml`.
- **CHANGELOG:** Tasks 28, 33, 34 and 38 add one line each under `## Unreleased` (28 and 34 under `### Highlights`). Other tasks add none: until Task 28 nothing a user sees changes.

## Decisions made in the plan

1. **Names and signatures of `flaxative-i18n`** are those of Task 1 and Task 2 below, fixed here so that Tasks 3 to 34 can be written against them before they merge.
2. **`msg!` forms:** `msg!("text")` and `msg!(ctx: "context", "text")`. Both expand to the text literal. The context travels as the first argument of `tc` and `tf!(ctx: …)`; the extractor pairs a `const` with its context by reading the `msg!`.
3. **Continuous merge, hidden picker.** `feat-i18n` goes into `settings` (and from there into `textchat` nightlies) after every wave. Until Task 28 the "Interface language" row is drawn only in developer mode, so no user meets a half-translated interface; `FLAXATIVE_LANG` works throughout for testers. "Regional format" is shown from Task 10 on (it is complete once Task 7 has merged).
4. **Text-mode switches of the screenshot suite** (Task 4): `FLUXER_TEXT_LEDGER=1` runs the suite in text mode and compares with `fixtures/golden-text/`; with `UPDATE_TEXT_LEDGER=1` it writes them; `FLAXATIVE_I18N_PSEUDO=1` (honoured only with the crate's `pseudo` feature, which only test builds enable) makes the pseudo-locale the process language and writes the texts to the target directory for `cargo xtask i18n coverage`.
5. **Who translates what, in a migration task** (the recipe below): a `const` holds source text and its display site calls `t`; a function that returns display text translates it itself. A core constant shown by the UI is marked in the core task and wrapped in `t` by the UI task that owns the display site; neither edits the other crate.
6. **`language.rs` is Task 10's and Task 34's**, the composer's files are shared by Tasks 18, 31 and 33: whichever merges second rebases and keeps both sides (marks and wraps do not overlap with new code).
7. **Settings search keywords** stay keyed by the row's source label; `for_label` is called with the source, and the index holds `t(label)`, the translated keywords, the source label and the source keywords (D14).
8. **`Speller`** (Task 31) answers with futures the UI runs through `iced::Task::perform`; its stub (`NoSpeller`) finds nothing, so every UI test runs without dictionaries.
9. **Locale groups of Tasks 35–38:** `fr es-ES es-419 pt-BR it ro en-GB`; `de nl sv-SE da no fi hu`; `pl cs hr lt bg ru uk el tr`; `ar he hi th vi id ja ko zh-CN zh-TW`.
10. **Sizes** are given per task as S (up to about 400 changed lines), M (up to about 1,200) or L (up to about 2,500); string counts come from spec §4.1 and are estimates.

---

## Review Focus

1. **English moved.** A word, a plural, a number or a date reads differently in English after a migration task. Pinned by the identity tests (Task 1), the text ledger (Task 4, exact, no tolerance), the unchanged goldens, the unchanged tests and `en_us_path_is_pinned` (Task 7).
2. **A string stays English in another language.** Marked but shown without `t`, or never marked. Pinned by the ratchet (Task 3), `cargo xtask i18n coverage` under the pseudo-locale (Task 4) and the sweep (Task 28).
3. **A translation breaks the client.** A `msgstr` with a missing argument, an unknown plural branch, an unclosed tag, or right-to-left text that reorders a name. Pinned by the build-time validation (Task 1, Task 2), `bad_translation_falls_back_to_english`, `text_arguments_are_isolated` (Task 2) and `i18n check`.
4. **Language state leaks.** A test that sets a language changes another test's output; a crate other than the app sets the process language; a selector stores translated text in settings or a draft. Pinned by `thread_override_does_not_leak` (Task 1), the `set_language` rule of `i18n check` (Task 3) and `language_change_leaves_stored_state_alone` (Task 6).
5. **The account's settings are clobbered.** A `locale` patch that drops other members; block 101 rewritten with `engine` changed or unknown members lost; another account's `locale` adopted. Pinned by `spellcheck_block_round_trips`, `engine_is_never_written` (Task 5) and `only_the_account_in_view_changes_the_language` (Task 6).
6. **Spellcheck leaks text or blocks typing.** A word sent anywhere; a download from another host; a file used before its checksum; a stale answer underlining the wrong word; a dictionary parsed on the UI thread. Pinned by `store_refuses_other_hosts`, `a_file_with_a_wrong_hash_is_deleted` (Task 32), `answers_for_an_older_revision_are_dropped` (Task 31) and `words_skips_code_urls_mentions_and_emoji` (Task 29).

## Dependency graph and waves

```text
Task ← depends on
 1 ← —            11–15, 17–22 ← 2, 3, 4      29 ← —
 2 ← 1            16 ← 12, 13, 14, 15          30 ← 5
 3 ← 1            23–26 ← 2, 3                 31 ← 29
 4 ← 1            27 ← 2, 3, 8                 32 ← 29, 30, 31
 5 ← —            28 ← 10, 11–27               33 ← 30, 31
 6 ← 1, 5                                      34 ← 10, 30, 31
 7 ← 2, 6                                      35–38 ← 28
 8 ← 6                                         39 ← all
 9 ← 1
10 ← 6, 7, 9
```

| Wave | Tasks | What lands |
|---|---|---|
| w1 | 1, 5, 29 | the i18n crate; proto members and block 101; the spell engine and its go/no-go |
| w2 | 2, 3, 4, 6 | ICU messages; the xtask commands and the ratchet baseline; the text ledger; the machine's language |
| w3 | 7, 9, 30, 31 | formats by locale; script fonts; spellcheck settings in the core; `Speller` and the squiggles |
| w4 | 8, 10, 11, 23 | the system locale and applying the language; the Language page; migration: login and startup; core chat |
| w5 | 12, 24, 32, 33 | migration: settings (account side); core admin and invites; the dictionary store; the composer's menu |
| w6 | 13, 14, 25, 34 | migration: settings (app side), settings (voice and media); core social and settings; the spellcheck settings section |
| w7 | 15, 17, 26, 27 | migration: keybinds; entity settings; core voice and shell; platform and app |
| w8 | 18, 19, 20, 21 | migration: messages and composer; modals, threads, forum; voice and streams; DMs, sidebar, profiles |
| w9 | 16, 22 | migration: settings search; widgets and message content |
| w10 | 28 | the sweep: catalogues synced, ratchet at zero, coverage empty, localized scenes, the picker shown to everyone |
| w11 | 35, 36, 37, 38 | the client's own strings in 33 languages (no compiling beyond `i18n check`) |
| w12 | 39 | acceptance checklist, parity, documents |

Three tracks share the waves: infrastructure (1–10), migration (11–28) and spellcheck (29–34, D15). Spellcheck is usable once w6 has merged, whatever the migration's state. If the 4-agent cap is taken by other work, the migration waves shrink first.

## Sizes

| Part | Tasks | Estimate |
|---|---|---|
| Infrastructure | 1–10 | about 9,000 new lines: `flaxative-i18n` 2,500, `xtask` 1,200, core 2,000, UI 2,300, platform and app 600, proto and devserver 400 |
| Migration | 11–28 | about 6,000 literal sites in about 430 files: UI 3,780 sites in 249 files, core about 2,350 in 146, platform and app about 130; mostly one-line edits; about 60 hand-written plurals or lists and under 200 sentence pieces converted |
| Spellcheck | 29–34 | about 6,500 new lines: `flaxative-spell` 1,500, core 700, UI 2,800, platform and app 1,500 |
| Finish | 35–39 | 33 PO files of 1,000 to 1,500 entries each; documents |
| Repository | | about 10 MB of trimmed PO files, 0.56 MB for the English dictionary, the script fonts (bar 8 MB) |
| Binary | | about 3 MB of catalogues, ICU data (bar 12 MB), fonts, the English dictionary |

## File structure

New:
- `crates/flaxative-i18n/{Cargo.toml,build.rs,README.md}`, `src/{lib.rs,locale.rs,catalogue.rs,language.rs,message.rs,format.rs,pseudo.rs,po.rs}`, `locales/{source.pot,upstream/<locale>.po,own/<locale>.po}`, `tests/{identity.rs,catalogue.rs,message.rs,locale.rs}`
- `xtask/src/i18n/{mod.rs,extract.rs,sync.rs,check.rs}`; `tools/i18n/{unmigrated.toml,not-text.toml,README.md}`
- `fixtures/golden-text/<scene>.txt`; `crates/flaxative-ui/src/testing/ledger.rs`
- `crates/flaxative-core/src/{language.rs,format.rs,settings/spellcheck.rs}`, `selectors/language_page.rs`; tests `language.rs`, `format_locale.rs`, `spellcheck_settings.rs`
- `crates/fluxer-proto/src/prefs/spellcheck.rs`; `fixtures/prefs/spellcheck_*.bin`
- `crates/flaxative-ui/assets/fonts/FluxerSans{Arabic,Hebrew,ThaiLooped,Devanagari,Bengali}-*.ttf`; `src/spell.rs`; `src/widgets/squiggles.rs`; `src/screens/main/composer/context_menu.rs`; `src/screens/settings/spellcheck.rs`; tests `language_page.rs`, `squiggles.rs`, `composer_context_menu.rs`, `spellcheck_settings.rs`
- `crates/flaxative-spell/{Cargo.toml,README.md}`, `src/{lib.rs,dictionary.rs,checker.rs,words.rs,detect.rs,table.rs}`, `assets/en/{index.aff,index.dic,LICENSE}`, `tests/{engine.rs,words.rs,detect.rs}`, `tools/spell/measure.md`
- `crates/flaxative-platform/src/{locale.rs,spell_store.rs}`; `apps/flaxative/src/spell_rt.rs`; `apps/flaxative/tests/{language_runtime.rs,spell_runtime.rs}`
- `docs/acceptance/i18n.md`

---

## The migration recipe (Tasks 11–27)

Each migration task does this for the files of its scope, and nothing outside them:

1. **Mark.** Every text shown to the user becomes `msg!("…")`: constants, array elements, `match` arms, literals in `text(…)`. Add `ctx:` where the original's entry has a `msgctxt` (the doc comment's descriptor says which; `source.pot` and the fork's PO are the reference).
2. **Wrap.** Every place that displays a marked constant calls `t` (or `tc`). A function that returns display text returns `t(…)` and loses `const` if it had it. Never translate a value that is compared, stored, logged or sent.
3. **Convert formatting.** A `format!` that builds a sentence becomes `tf!` over one message. Use the original's `msgid` when its English output is byte-identical to today's; else keep today's wording as the client's own message and note it for a `parity` issue. Hand-written plurals and lists become ICU `plural` messages and `format::list`. Sentence pieces become one message with tags, drawn with `t_rich`.
4. **List what is not text** in `tools/i18n/not-text.toml`.
5. **Prove it.** `cargo xtask i18n check` shows the task's files gone from `unmigrated.toml`; `cargo xtask i18n ledger` passes with no file changed; `cargo xtask i18n coverage -- <scene prefixes of the area>` lists nothing; the crate's tests pass unedited.
6. **Report** the number of strings marked, the messages that kept the client's wording, the pieces joined, and anything displayed from stored state.

Commit message: `i18n(<area>): mark and translate the strings of <scope>`.

---

### i18n 1: `flaxative-i18n` the crate, the catalogues and the language

**Depends on:** — · **Crates:** `flaxative-i18n` (new) · **Size:** L · spec §5.1, §5.2, §5.4, §3.2, §3.3

**Files:** Create the crate (`lib.rs`, `locale.rs`, `catalogue.rs`, `language.rs`, `pseudo.rs`, `po.rs`, `build.rs`, README), `locales/source.pot` (empty), `locales/upstream/.gitkeep`, `locales/own/.gitkeep`, a test catalogue `tests/data/fr.po`. Modify: workspace `Cargo.toml`, `CLAUDE.md` (crate rules: what `flaxative-i18n` is, who may set the language).

**Interfaces (Produces):**
```rust
#[macro_export] macro_rules! msg { ($s:literal) => { $s }; (ctx: $c:literal, $s:literal) => { $s }; }
pub fn t(source: &'static str) -> &'static str;                       // English: `source` itself
pub fn tc(context: &'static str, source: &'static str) -> &'static str;
pub fn lookup(context: Option<&str>, source: &str) -> Option<&'static str>;   // for sources that are not 'static
// locale.rs
pub struct Locale { pub code: &'static str, pub english_name: &'static str, pub native_name: &'static str, pub flag: Option<&'static str> }
pub const LOCALES: [Locale; 44];                                      // LocaleUtils.ts:190-236, in its order
pub const SOURCE: &str = "en-US";
pub fn resolve_locale(tag: &str) -> Option<&'static str>;             // I18n.ts:104-146
pub fn normalize_locale(tag: Option<&str>) -> &'static str;           // falls back to en-US
pub enum Direction { Ltr, Rtl }
pub fn direction_of(code: &str) -> Direction;                         // ar, he, fa, ur
// language.rs
pub fn set_language(code: &str);                                      // process-wide; the app only
pub fn language() -> &'static str;                                    // the thread's override, else the process's
pub fn direction() -> Direction;
pub fn with_language<R>(code: &str, f: impl FnOnce() -> R) -> R;      // this thread only, restores on unwind
// pseudo.rs (feature `pseudo`)
pub const PSEUDO: &str = "x-pseudo";                                  // wraps every translated string in ⟦ ⟧
```
`build.rs`: for each locale, read `own/<locale>.po` then `upstream/<locale>.po` (first wins), drop entries with an empty `msgstr`, write a zstd table of (context, source, translation); fail the build on a PO syntax error. A catalogue is decompressed on first use into a map and kept for the life of the process.

- [ ] **Step 1: Failing tests:** `english_is_identity` (pointer-equal; proptest over arbitrary strings); `french_looks_up_and_context_separates` (the test catalogue); `missing_translation_is_the_source`; `resolve_locale_matches_the_original` (a table of 60 tags from the rules of `I18n.ts`: `fr-CA → fr`, `zh-Hant-HK → zh-TW`, `pt-AO → pt-PT`, `nb → no`, `tl → fil`, `xx → None`); `locales_are_the_original_44_in_order`; `direction_of_ar_and_he_is_rtl`; `thread_override_does_not_leak` (two threads, one French); `with_language_restores_on_panic`; `pseudo_wraps_translations_only`; `po_parser_reads_multiline_and_escapes`; `build_drops_empty_msgstr`.
- [ ] **Step 2–4:** FAIL → implement → PASS → gate.
- [ ] **Step 5: Commit** `feat(i18n): the flaxative-i18n crate, catalogues and the active language`.

### i18n 2: `flaxative-i18n` messages with arguments

**Depends on:** 1 · **Crates:** `flaxative-i18n` · **Size:** L · spec §5.3, §7.2, §3.1 · new dependency `icu_plurals`

**Files:** Create `src/message.rs` (parser), `src/format.rs` (formatter), `tests/message.rs`. Modify `build.rs` (validate every translation against its source), `lib.rs`, README.

**Interfaces (Produces):**
```rust
pub enum Arg<'a> { Text(&'a str), Int(i64), Float(f64) }
pub type Args<'a> = [(&'static str, Arg<'a>)];                        // positional args are named "0", "1"
pub fn format(source: &'static str, args: &Args<'_>) -> String;
pub fn format_ctx(context: &'static str, source: &'static str, args: &Args<'_>) -> String;
pub enum Part { Text(String), Tag(u8, Vec<Part>) }
pub fn t_rich(source: &'static str, args: &Args<'_>) -> Vec<Part>;
#[macro_export] macro_rules! tf { /* tf!(MSG, name = value, …) and tf!(ctx: "c", MSG, …) */ }
pub fn set_number_formatter(f: fn(locale: &str, n: f64) -> String);  // `#`; the core installs ICU's (Task 7); default: plain digits
pub fn validate(source: &str, translation: &str, locale: &str) -> Result<(), MessageError>;
```
Grammar: named and positional arguments, `plural` (`=N`, `zero one two few many other`), `select`, `#`, apostrophe quoting, numbered tags. Parsed messages are cached per (language, source). A text argument is wrapped in `U+2068 … U+2069` when the language or the argument is right-to-left.

- [ ] **Step 1: Failing tests:** `plain_arguments`; `plural_english_one_other`; `plural_french_many`, `plural_russian_few_many`, `plural_arabic_six_categories`, `plural_japanese_other_only` (through `with_language` and the test catalogue); `exact_match_wins` (`=0`); `hash_is_the_number`; `select_falls_back_to_other`; `apostrophes_quote_as_icu`; `tags_nest_and_keep_order`; `text_arguments_are_isolated`; `bad_translation_falls_back_to_english` (unknown argument, unclosed brace, unclosed tag: English shown, no panic, proptest over arbitrary `msgstr`); `validate_rejects_missing_argument_and_extra_tag`; `every_plural_message_of_the_original_parses` (a fixture of the 372 `msgid`s, `fixtures/i18n/plural_msgids.txt`); `english_output_equals_format_macro` (20 pairs of a `tf!` and the `format!` it replaces).
- [ ] **Step 2–4:** FAIL → implement → PASS → gate (record the release binary's growth from `icu_plurals` in the report).
- [ ] **Step 5: Commit** `feat(i18n): ICU messages with plural rules, tf! and t_rich`.

### i18n 3: `xtask` extract, sync, check and the ratchet baseline

**Depends on:** 1 · **Crates:** `xtask` (and `tools/i18n/`, `CLAUDE.md`) · **Size:** L · spec §5.4, §10

**Files:** Create `xtask/src/i18n/{mod.rs,extract.rs,sync.rs,check.rs}`, `tools/i18n/{unmigrated.toml,not-text.toml,README.md}`, `xtask/tests/i18n.rs`. Modify `xtask/src/main.rs` (the `i18n` command; `check` and `ledger` as steps of `ci`), `xtask/README.md`, `CLAUDE.md` (Working style: "Strings: a text shown to the user is marked with `msg!` and displayed through `t`; `cargo xtask i18n check` fails on an unmarked one in a migrated file").

**Behaviour:**
- `extract`: scans non-test Rust of `crates/` and `apps/` for `msg!` (both forms) and writes `locales/source.pot`, sorted, with each entry's files.
- `sync --from <dir>`: for each of the 43 non-source locales, the entries of `<dir>/fluxer_app/src/features/i18n/locales/<locale>/messages.po` whose (context, `msgid`) is in `source.pot` and whose `msgstr` is not empty → `locales/upstream/<locale>.po`, no comments, header naming the fork's commit. Prints, per locale, found and missing; writes the missing sources (the client's own strings) to `locales/own/TODO.pot`.
- `check`: (a) the ratchet: text-like literals outside `msg!`/`tf!`, tests, comments, logs, asserts, attributes and `not-text.toml`, per file, against `unmigrated.toml` (fails if a count rose or a file not listed has one); (b) `set_language` called outside `apps/flaxative`; (c) `flaxative_i18n::validate` over every vendored translation; (d) every entry of `not-text.toml` still exists.
- `ledger` and `coverage [-- <prefix>…]`: run `flaxative-ui`'s `screenshots` test binary with the switches of Decision 4; `coverage` then lists texts that are a `msgid` of `source.pot` and appear unwrapped.
- The baseline: `unmigrated.toml` is generated once by this task and committed.

- [ ] **Step 1: Failing tests** (on a fixture tree under `xtask/tests/data/i18n/`): `extract_finds_both_forms_and_contexts`; `extract_ignores_tests_and_comments`; `sync_takes_only_used_translated_entries`; `sync_keeps_msgctxt_apart`; `check_fails_when_a_count_rises`; `check_fails_on_set_language_in_a_library`; `check_fails_on_an_invalid_translation`; `coverage_lists_a_marked_text_shown_without_t`.
- [ ] **Step 2–4:** FAIL → implement → PASS → run `extract` and generate the baseline → gate.
- [ ] **Step 5: Commit** `feat(xtask): i18n extract, sync, check and the ratchet baseline`. Report the baseline's totals per crate.

### i18n 4: `flaxative-ui` the text ledger

**Depends on:** 1 · **Crates:** `flaxative-ui` · **Size:** M · spec §10

**Files:** Create `src/testing/ledger.rs`, `tests/text_ledger.rs`, `fixtures/golden-text/README.md`, `tools/i18n/ledger-skip.toml`. Modify `src/offscreen.rs` (`render*`: in text mode, lay out with the software renderer, collect the frame's texts, return a blank image), `src/testing/mod.rs` (`assert_matches_golden`: in text mode compare or write `fixtures/golden-text/<name>.txt`, one text per line, escaped), `Cargo.toml` (`flaxative-i18n` with `pseudo` as a dev-dependency), README.

- [ ] **Step 1: Check first** that the whole suite lays out in text mode without a GPU. A scene that cannot goes in `ledger-skip.toml` with its reason; more than 30 skipped is a stop-and-report.
- [ ] **Step 2: Failing tests:** `text_mode_collects_every_text_in_layout_order`; `a_changed_word_fails_with_both_lines_shown`; `update_writes_the_file`; `pseudo_mode_writes_to_the_target_dir_and_compares_nothing`; `text_mode_needs_no_adapter`.
- [ ] **Step 3–4:** implement → PASS. Write the ledger (`UPDATE_TEXT_LEDGER=1`), commit `fixtures/golden-text/` (about 680 files).
- [ ] **Step 5:** Gate; the ledger passes twice in a row and under `--test-threads=1` and the default.
- [ ] **Step 6: Commit** `test(ui): the text ledger, an exact record of every scene's texts`.

### i18n 5: `fluxer-proto` locale, regional format and the spellcheck block

**Depends on:** — · **Crates:** `fluxer-proto`, then `fluxer-devserver` (serialised in this task) · **Size:** M · spec §3.4, §3.6, §8.4

**Files:** Create `crates/fluxer-proto/src/prefs/spellcheck.rs`, `fixtures/prefs/spellcheck_{full,engine_only,unknown_members}.bin`. Modify `models/settings.rs` (`regional_format()` accessor, off the `NOT_READ` list; `UserSettingsPatch::{locale, regional_format}`), `prefs/mod.rs` (field 101), the devserver's settings handler (accepts and echoes both members; validates `regional_format` against the original's pattern), READMEs.

**Interfaces (Produces):**
```rust
pub enum RegionalFormat { SameAsLanguage, System, Tag(String) }       // null, "system", "fr-CA"
impl UserSettings { pub fn regional_format(&self) -> RegionalFormat; }
pub struct SpellcheckPrefs { pub enabled: bool /* default true */, pub auto_detect: bool /* default true */,
                             pub languages: Vec<String>, pub personal_dictionary: Vec<String> }
impl SyncedPreferences { pub fn spellcheck(&self) -> SpellcheckPrefs; pub fn set_spellcheck(&mut self, v: &SpellcheckPrefs); }
```
- [ ] **Step 1: Failing tests:** `regional_format_reads_null_system_and_tag`; `an_invalid_regional_format_is_same_as_language`; `patch_sends_only_the_members_set`; `spellcheck_block_round_trips` (`encode(decode(x)) == x` on the three fixtures); `engine_is_never_written` (set every member, `engine = "system"` survives byte for byte); `unknown_members_survive`; `defaults_without_the_block`; devserver `settings_patch_echoes_locale_and_regional_format`, `a_bad_regional_format_is_refused`.
- [ ] **Step 2–4:** FAIL → implement → PASS → gate.
- [ ] **Step 5: Commit** `feat(proto): locale, regional format and the spellcheck preferences`.

### i18n 6: `flaxative-core` the machine's language

**Depends on:** 1, 5 · **Crates:** `flaxative-core` · **Size:** M · spec §5.5, §5.6

**Files:** Create `src/language.rs`, `src/selectors/language_page.rs`, `tests/language.rs`. Modify `machine/settings.rs` (`language: Option<String>`, stored), `event.rs`/`effect.rs`/`app.rs` (registrations), `Cargo.toml`, README.

**Interfaces (Produces):**
```rust
pub enum LanguageAction { Choose(&'static str), SystemLocale(String) }          // UserAction::Language / a runtime event
pub enum Effect::ApplyLanguage(&'static str)                                    // the runtime calls set_language
pub fn startup_language(machine: Option<&str>, system: &str, forced: Option<&str>) -> &'static str;
pub fn formatting_locale(app: &App) -> String;                                  // regional format resolved, spec §3.4
pub struct LanguageOption { pub code, pub name: &'static str /* t(english_name) */, pub native_name, pub flag, pub search: String }
pub fn language_options(app: &App) -> Vec<LanguageOption>;                      // sorted as the original
pub struct RegionalOption { pub value: RegionalFormat, pub name: String, pub sample: String, pub search: String }
pub fn regional_options(app: &App) -> Vec<RegionalOption>;                      // "Same as language", "System format", the 72 tags
```
Rules of spec §5.5: `Choose` writes the machine's language, emits `ApplyLanguage` and a settings write of `locale` for the account in view; a `locale` arriving for the account in view is adopted, for another account it is not; the first sign-in adopts when the machine never chose; a failed write leaves the language and raises a toast.

- [ ] **Step 1: Failing tests:** `startup_prefers_forced_then_machine_then_system_then_english`; `choose_writes_machine_and_patches_the_account_in_view`; `only_the_account_in_view_changes_the_language`; `first_sign_in_adopts_when_never_chosen`, `…_not_when_chosen`; `a_failed_write_keeps_the_language_and_toasts`; `language_change_leaves_stored_state_alone` (drafts, settings and the stored machine file hold no translated text); `formatting_locale_follows_null_system_and_tag`; `the_72_regional_tags_are_the_original`; `options_search_ignores_case_and_accents`.
- [ ] **Step 2–4:** FAIL → implement → PASS → gate.
- [ ] **Step 5: Commit** `feat(core): the machine's interface language and its rules`.

### i18n 7: `flaxative-core` formats by locale

**Depends on:** 2, 6 · **Crates:** `flaxative-core` · **Size:** L · spec §6 · new dependencies `icu_decimal`, `icu_datetime`, `icu_list`, `icu_collator`

**Files:** Create `src/format.rs`, `tests/format_locale.rs`. Modify `src/time/format.rs` (each function takes the formatting locale through `TimeSettings`; the `en-US` path untouched), `time/mod.rs`, the selectors that build `TimeSettings`, `Cargo.toml`, README.

**Interfaces (Produces):** `TimeSettings::locale: FormatLocale` (default `en-US`); `format::number(n, &FormatLocale) -> String`; `format::list(items, ListKind::{And, Or, Unit}, &FormatLocale) -> String`; `format::compare(a, b, &FormatLocale) -> Ordering`; installs `flaxative_i18n::set_number_formatter` on first use.

- [ ] **Step 1: Measure first:** the release binary before and after linking the four crates with compiled data. Above 12 MB: build the data for the 44 locales and the 72 tags only, inside this task, and report both numbers.
- [ ] **Step 2: Failing tests:** `en_us_path_is_pinned` (every existing test of `time::format` unedited, plus a table of 40 instants × every text form compared between the pinned path and ICU's `en-US`; differences written to the report, not fixed); `french_today_at` ("Aujourd'hui à 14:30" with the test catalogue); `german_date_is_day_month_year`; `japanese_date`; `time_format_setting_overrides_the_locale`; `timestamp_format_setting_overrides_the_locale`; `number_grouping_fr_de_en_in`; `list_and_or_in_fr_es_ja`; `an_unknown_tag_formats_as_en_us`; `server_data_near_year_9999_never_panics`.
- [ ] **Step 3–5:** FAIL → implement → PASS → gate.
- [ ] **Step 6: Commit** `feat(core): dates, times, numbers and lists follow the regional format`.

### i18n 8: `flaxative-platform` and `apps/flaxative` the system locale and applying the language

**Depends on:** 6 · **Crates:** `flaxative-platform`, then `apps/flaxative` (two crates, serialised in this task) · **Size:** M · spec §5.5 · `sys-locale` becomes a direct dependency

**Files:** Create `crates/flaxative-platform/src/locale.rs` (`system_locale() -> String`, `en-US` when unknown), `apps/flaxative/tests/language_runtime.rs`. Modify `apps/flaxative/src/{main.rs,runtime.rs,config.rs}` (`FLAXATIVE_LANG`; `set_language` before the first frame from the stored machine settings; `Effect::ApplyLanguage`; `client_properties` sends the language and the system's locale, `runtime.rs:4427-4428`), `account_link.rs` (`effect_name`), READMEs.

- [ ] **Step 1: Failing tests** (devserver, no window): `starts_in_the_stored_language`; `forced_language_wins`; `identify_carries_locale_and_system_locale`; `choosing_a_language_patches_the_account_and_applies`; `a_remote_locale_change_is_applied`.
- [ ] **Step 2–4:** FAIL → implement → PASS → gate (Windows clippy: `sys-locale` has per-OS code).
- [ ] **Step 5: Commit** `feat(app): start in the user's language and follow its changes`.

### i18n 9: `flaxative-ui` script fonts and right-to-left text

**Depends on:** 1 · **Crates:** `flaxative-ui` · **Size:** M · spec §7

**Files:** Create the TrueType files of the fork's Arabic, Hebrew, Thai Looped, Devanagari and Bengali builds (weights 400, 500, 600, 700; converted as `assets/fonts/README.md` describes for the Latin ones), their licence notices, `tests/script_fonts.rs`. Modify `src/theme/fonts.rs` (register them; fallback order after "Fluxer Sans"), `assets/fonts/{README.md,NOTICE.md}`.

- [ ] **Step 1: Measure and check first:** the files' total size (bar 8 MB; above it, drop weight 500 and report); how a text widget aligns a right-to-left line by default.
- [ ] **Step 2: Failing tests:** `arabic_hebrew_thai_hindi_bengali_have_no_missing_glyphs` (shape a sentence of each, no `.notdef`); `latin_keeps_fluxer_sans_in_mixed_text`; `an_rtl_text_aligns_to_the_right_edge_of_its_box` (under `with_language("ar")`); `english_layout_is_unchanged` (the text ledger and a pixel comparison of three existing scenes under the software renderer).
- [ ] **Step 3: Scenes:** none here (Task 28 draws the localized ones).
- [ ] **Step 4–5:** implement → PASS → gate. **No existing golden changes**: registering fallback fonts must not move Latin text.
- [ ] **Step 6: Commit** `feat(ui): fonts for Arabic, Hebrew, Thai, Devanagari and Bengali`.

### i18n 10: `flaxative-ui` the Language page

**Depends on:** 6, 7, 9 · **Crates:** `flaxative-ui` · **Size:** M · spec §5.6, §3.5

**Files:** Modify `src/screens/settings/language.rs` (the two pickers above "Time format"; its strings marked and wrapped), `src/widgets/form.rs` (a search field at the top of `dropdown`, opt-in), `screens/settings/{mod.rs,search.rs}` (the rows in the index), `tests/screenshots.rs`, `screenshot_suite.rs`, `docs/screenshots/README.md`. Create `tests/language_page.rs`.

Strings, word for word (`LanguageTab.tsx:50-121` and `SharedDescriptors.ts`): "Interface language"; "Search languages…"; "Select interface language"; "{languageName} flag"; "Help translate {PRODUCT_NAME} into your language on <0>weblate.fluxer.tools</0>."; "Don't see your language?"; "Regional format"; "Same as language"; "System format"; "Search formats…"; "Select regional format"; "Regional format: {format}"; "Dates, times and numbers follow this format. Prices stay in the currency of your billing country."; the client's own "Install a font for this language to see it correctly." and "Your account's language could not be updated.".

- [ ] **Step 1: Failing tests:** `the_picker_lists_44_languages_with_native_names`; `search_matches_name_native_name_and_code`; `choosing_emits_the_language_action`; `the_interface_language_row_is_drawn_only_in_developer_mode` (Decision 3; Task 28 removes it); `regional_format_writes_null_system_or_the_tag`; `samples_follow_the_option`; `the_font_notice_shows_for_ja_without_a_font`; `existing_time_and_date_sections_are_unchanged`.
- [ ] **Step 2: Scenes:** `settings_language_full` (+ `light_`; developer mode, both pickers), `settings_language_picker_open`, `settings_regional_format_open`. The existing `settings_language` golden and its text ledger file gain the "Regional format" row: this task is a feature task and may change that one scene; it names it in its report, and the main session redraws it. No other existing golden changes.
- [ ] **Step 3–5:** FAIL → implement → PASS → gate. Report the scene names.
- [ ] **Step 6: Commit** `feat(ui): interface language and regional format in Settings → Language`.

---

### i18n 11–22: `flaxative-ui` migration, by area

Each follows the recipe. **Depends on:** 2, 3, 4 (16 also on 12–15) · **Crates:** `flaxative-ui` only. Scopes are disjoint; a file not named in any scope belongs to Task 22.

| Task | Scope (`crates/flaxative-ui/src/…`) | Literals (est.) | Size | Notes |
|---|---|---|---|---|
| 11 | `screens/login.rs`, `screens/login/`, `screens/startup.rs`, `screens/storage_notice.rs`, `screens/main/add_account.rs`, the browser sign-in view | 300 | M | shown before sign-in: the language is the system's |
| 12 | `screens/settings/{account,accounts,security,privacy,data_request,authorized_apps,blocked_users,devices,password_modal,totp_modal,username_modal,backup_codes_modal,recovery_kit_modal,danger_modals}.rs` | 380 | M | |
| 13 | `screens/settings/{profile,appearance,themes,accessibility,chat,advanced_chat,advanced,notifications,desktop,streamer,companion_apps,client_info,placeholder,nav,mod}.rs` (not `language.rs`) | 480 | L | |
| 14 | `screens/settings/voice_video/`, `screens/settings/{advanced_media,game_activity}.rs` | 260 | M | device and encoder names are data, not text |
| 15 | `screens/settings/{keybinds,system_shortcuts}.rs`, `keybinds.rs`, `widgets/keybind_recorder.rs` | 300 | M | key names ("Ctrl", "Shift") follow the original's messages where it has them |
| 16 | `screens/settings/{search,search_keywords}.rs` | 480 | M | Decision 7; `tests/settings_search.rs` stays as it is; new test `search_finds_translated_and_english_labels` |
| 17 | `screens/entity_settings/` | 220 | M | |
| 18 | `screens/main/{messages,pins,inbox,media}.rs`, `screens/main/{composer,message_actions,menus,search}/` | 330 | M | `EDIT_HINT`'s five pieces become one message with tags |
| 19 | `screens/main/{modals,threads,forum,announcements,expressions}/`, `screens/main/media_viewer.rs` | 400 | L | |
| 20 | `screens/main/{call,calls,screenshare,soundboard}/`, `screens/main/{voice_panel,voice_details,voice_participants,voice_note,participant_menu,stream_menu,stream_hover,streamer_bar,camera_preview}.rs` | 350 | M | |
| 21 | `screens/main/{dms,friends,members_page,profile_modal}/`, `screens/main/{sidebar,guild_rail,header,member_list,profile_popout,status_popout,user_area,quick_switcher,cosmetics_picker,flag_picker,personal_banner,banner_upload,tag_card,update_button,cards,account_state}.rs` | 380 | M | |
| 22 | `widgets/`, `app.rs`, `message.rs`, `overlay.rs`, `shell.rs`, `files.rs`, `images.rs`, and every file no other scope names | 300 | M | `cosmetic_fonts.rs` and syntax names go to `not-text.toml` |

- [ ] **Per task, Steps 1–6 of the recipe.**
- [ ] **Per task, added tests:** one `<area>_is_translated` test per screen of the area under `with_language` and the test catalogue (a French label appears; a name from the fixture does not change), and one `<area>_plurals` test for each converted plural.
- [ ] **Per task: Commit** as the recipe says.

### i18n 23–26: `flaxative-core` migration, by module

Each follows the recipe. **Depends on:** 2, 3 · **Crates:** `flaxative-core` only. A module not named belongs to Task 26.

| Task | Scope (`crates/flaxative-core/src/…`) | Literals (est.) | Size | Notes |
|---|---|---|---|---|
| 23 | `chat/`, `messages.rs`, `read_aloud/` | 450 | L | system messages: one message per sentence with the name as an argument, replacing `" has left the group."`-style pieces; the 17 welcomes; call durations through `format::list` once Task 7 has merged, else kept and noted; narration keeps its English until Task 28 decides with read aloud's voice rule |
| 24 | `admin/`, `invites.rs`, `template_import.rs`, `guild_tags.rs`, `report.rs` | 600 | L | permission names and descriptions are the original's messages; server error codes are not text |
| 25 | `social.rs`, `menus/`, `profile_edit/` (not `time_zones.rs`, which is `not-text`), `presence.rs`, `selectors/`, `settings/`, `settings_tabs.rs`, `settings_search.rs`, `notif_settings.rs`, `switcher.rs`, `recovery.rs` | 650 | L | `SettingsGroup::label` and its like stop being `const fn` |
| 26 | `voice/`, `shell/`, `overlay/`, `games/`, `update*`, `storage`, and every module no other scope names | 550 | L | `{productName}` stays an argument; desktop-specific instructions are the client's own strings |

- [ ] **Per task, Steps 1–6 of the recipe** (coverage is run by the UI tasks; a core task runs the crate's tests and the ledger).
- [ ] **Per task, added tests:** `<module>_texts_translate` under `with_language`, and the unit tests of every converted function unedited.

### i18n 27: `flaxative-platform` and `apps/flaxative` migration

**Depends on:** 2, 3, 8 · **Crates:** `flaxative-platform`, then `apps/flaxative` (serialised) · **Size:** S · about 130 strings

Scope: the tray menu, notification titles and actions, file dialog titles, the overlay's fault line, the storage notices the runtime raises. Not text: D-Bus names, key names, desktop-entry keys, logs, `--debug-info` (diagnostics stay English). The tray and its menu are rebuilt on `Effect::ApplyLanguage`.

- [ ] Recipe Steps 1–6; tests `tray_menu_follows_the_language`, `notification_actions_are_translated`.

### i18n 28: the sweep

**Depends on:** 10, 11–27 · **Crates:** `flaxative-ui` tests, `tools/i18n`, docs; a fix in the crate that needs it, serialised · **Size:** M

- [ ] **Step 1:** Main session: `cargo xtask i18n extract` and `sync --from <fork checkout at 92fbde20e>`; commit `source.pot`, `upstream/*.po`, `own/TODO.pot`. Report: messages shared with the original, the client's own, per locale found and missing.
- [ ] **Step 2:** `unmigrated.toml` is empty; `i18n check` treats any unmarked text-like literal as an error from now on.
- [ ] **Step 3:** `cargo xtask i18n coverage` over the whole suite lists nothing; each finding is fixed in its crate or filed.
- [ ] **Step 4:** Walk the client in French with `FLAXATIVE_LANG=fr` against the devserver (under `dbus-run-session`, the forbid variables set): list English left on screen by area, and text stored in state that kept its language (spec §5.2).
- [ ] **Step 5: Scenes:** `fr_chat`, `fr_settings_language`, `de_settings_notifications`, `ar_chat`, `ar_settings_language`, `th_settings_language`; tests `french_chat_has_no_english_label`, `arabic_text_is_right_aligned`.
- [ ] **Step 6:** Remove the developer-mode condition of the "Interface language" row (Decision 3); read aloud's narration and voice rule follow the interface language where the original's do.
- [ ] **Step 7:** Gate. **Commit** `feat(i18n): the interface in the original's languages`; CHANGELOG Highlights: "Flaxative now speaks your language: choose it in Settings → Language. (#1240)".

---

### i18n 29: `flaxative-spell` the engine

**Depends on:** — · **Crates:** `flaxative-spell` (new) · **Size:** L · spec §8.2, §8.3, §3.6 · new dependencies `spellbook`, `whatlang`

**Files:** Create the crate (`dictionary.rs`, `checker.rs`, `words.rs`, `detect.rs`, `table.rs`, README), `assets/en/{index.aff,index.dic,LICENSE}` (the files of `dictionary-en@4.0.0`, checked against the table's SHA-256), `tests/{engine.rs,words.rs,detect.rs}`, `tools/spell/measure.md`. Modify workspace `Cargo.toml`, `CLAUDE.md` (crate rules).

**Interfaces (Produces):** those of spec §8.2, plus
```rust
pub struct Package { pub name: &'static str, pub version: &'static str, pub aff: FileSpec, pub dic: FileSpec }  // size, sha256
pub const PACKAGES: [Package; 39];                                   // SpellcheckDictionaries.ts, copied
pub fn package_for(tag: &str) -> Option<&'static Package>;           // the 44 tags, :293-339
pub const BUILT_IN_WORDS: [&str; 5];                                 // "Fluxer", "fluxer", "Hampus", "Flaxative", "flaxative"
pub fn english() -> &'static Dictionary;                             // the bundled one, parsed once
```
- [ ] **Step 1: The go/no-go, first.** With the 39 dictionaries fetched by hand into a directory outside the repository (not by a test, not committed), measure for each: parses or not, load time, resident memory, 10,000 checks, 50 suggestions. Write `tools/spell/measure.md`. **Bar** (spec §8.2): 36 of 39 load and pass their word list; English under 300 ms; 40 of 50 English typos have the intended word in the first six. Missed: stop, open a `question` issue with the numbers, and do not go on to Step 2.
- [ ] **Step 2: Failing tests:** `english_accepts_and_rejects`; `any_dictionary_accepting_is_correct`; `personal_and_built_in_words_are_accepted`; `suggest_returns_at_most_twelve_deduplicated`; `words_skips_code_urls_mentions_and_emoji` (code spans and fences, `https://…`, `@name`, `#channel`, `<@123>`, `:smile:`, `<:name:123>`, words with digits); `words_are_byte_ranges_on_char_boundaries` (proptest over arbitrary text, no panic); `detect_among_available_only`; `detect_needs_three_characters_and_reads_2000`; `english_prefers_en_gb_when_asked`; `table_has_39_packages_and_44_tags`; `bundled_english_matches_the_table_hash`; `a_malformed_aff_is_an_error_not_a_panic`.
- [ ] **Step 3–5:** FAIL → implement → PASS → gate.
- [ ] **Step 6: Commit** `feat(spell): the spellcheck engine over spellbook, with the original's dictionary table`.

### i18n 30: `flaxative-core` spellcheck settings

**Depends on:** 5 · **Crates:** `flaxative-core` · **Size:** M · spec §8.4

**Files:** Create `src/settings/spellcheck.rs`, `tests/spellcheck_settings.rs`. Modify `settings/mod.rs`, `selectors/settings_pages.rs`, registrations, README.

**Interfaces (Produces):** `SpellcheckAction::{SetEnabled(bool), SetAutoDetect(bool), ToggleLanguage(String), AddWord(String), RemoveWord(String)}` under `UserAction::Settings`; `selectors::spellcheck(app) -> SpellcheckPrefs` (the account in view); writes through the synced-preferences queue.

- [ ] **Step 1: Failing tests:** `defaults_are_on_and_detect`; `toggle_language_is_case_insensitive`; `add_word_trims_dedupes_and_keeps_order`; `remove_word`; `a_write_rewrites_only_block_101`; `an_unreadable_snapshot_is_not_overwritten`; `a_remote_update_replaces_the_values`; `the_account_in_view_decides`.
- [ ] **Step 2–4:** FAIL → implement → PASS → gate.
- [ ] **Step 5: Commit** `feat(core): spellcheck preferences, synced with the original's`.

### i18n 31: `flaxative-ui` `Speller` and the squiggles

**Depends on:** 29 · **Crates:** `flaxative-ui` (and `CLAUDE.md`) · **Size:** L · spec §8.5

**Files:** Create `src/spell.rs`, `src/widgets/squiggles.rs`, `tests/squiggles.rs`. Modify `src/widgets/composer.rs` (the layer in the stack), `screens/main/composer/{mod.rs,edit.rs}` (revision counter, the 300 ms debounce, the ranges in the view state), `app.rs` (the injected service), `CLAUDE.md` (the sanctioned service), README.

**Interfaces (Produces):**
```rust
pub trait Speller: Send + Sync {
    fn check(&self, text: String, languages: SpellLanguages) -> BoxFuture<'static, Vec<Range<usize>>>;
    fn suggest(&self, word: String, languages: SpellLanguages) -> BoxFuture<'static, Vec<String>>;
    fn status(&self) -> Vec<DictionaryStatus>;          // tag, Bundled | Installed | Ready | Downloading(u8) | Failed | Absent
    fn ensure(&self, tag: String);                      // start a download if needed
}
pub struct NoSpeller;                                   // finds nothing
pub fn squiggles<'a, M>(text: &str, ranges: &[Range<usize>], fonts: …) -> Element<'a, M>;
```
- [ ] **Step 1: Check first** that a paragraph laid out with the editor's fonts, size, line height and width wraps as the editor does, over 200 generated drafts with bold, code and emoji. If not: the fallback of spec §8.5 (a patch to `third_party/iced_widget` exposing a range's bounds, written into its `PATCHES.md`), in this task; say so in the report.
- [ ] **Step 2: Failing tests:** `a_check_is_requested_300_ms_after_the_last_edit`; `answers_for_an_older_revision_are_dropped`; `only_the_focused_composer_is_checked`; `nothing_is_checked_when_disabled`; `the_word_under_the_cursor_is_not_marked_while_typed`; `ranges_map_to_bounds_on_wrapped_lines`; `the_layer_takes_no_input`; `no_speller_marks_nothing`; `the_edit_box_is_checked_too`.
- [ ] **Step 3: Scenes:** `composer_misspelled` (+ `light_`), `edit_box_misspelled` (a test `Speller` that marks fixed ranges).
- [ ] **Step 4–6:** FAIL → implement → PASS → gate. **No existing golden changes**: an empty layer draws nothing.
- [ ] **Step 7: Commit** `feat(ui): misspelled words are underlined in the composer`.

### i18n 32: `flaxative-platform` and `apps/flaxative` the dictionary store and `spell_rt`

**Depends on:** 29, 30, 31 · **Crates:** `flaxative-platform`, then `apps/flaxative` (serialised) · **Size:** L · spec §8.3, §8.5

**Files:** Create `crates/flaxative-platform/src/spell_store.rs`, `apps/flaxative/src/spell_rt.rs`, `apps/flaxative/tests/spell_runtime.rs`. Modify `apps/flaxative/src/{runtime.rs,desktop_rt.rs}` (injection), `config.rs` (`FLAXATIVE_SPELL_BASE_URL` for tests, `FLUXER_SPELL_FORBID=1`), READMEs.

Behaviour: resolve a tag to bundled English, a system dictionary (Linux: `hunspell` and `myspell` under `/usr/share` and `XDG_DATA_DIRS`), the cache, or a download with the existing `Downloader` (15 s timeout; retries after 5, 15 and 45 s; size and SHA-256 before use; a bad file deleted; host allow-list `fluxerstatic.com` unless the test variable is set). Dictionaries are parsed on the blocking pool; a `Checker` is rebuilt when the languages or the personal words change. With "Detect while typing", the detected tag is ensured after its third detection in a session. Logs carry tags, sizes and error kinds, never text or words.

- [ ] **Step 1: Failing tests** (a server on `127.0.0.1`): `english_works_with_no_network`; `a_system_dictionary_is_preferred_to_a_download`; `a_download_lands_in_the_cache_and_is_reused`; `a_file_with_a_wrong_hash_is_deleted`; `a_wrong_size_is_refused_before_hashing`; `store_refuses_other_hosts`; `retries_then_fails_and_reports_failed`; `detect_downloads_only_after_three_detections`; `personal_words_rebuild_the_checker`; `nothing_is_logged_of_the_text`; `forbid_variable_disables_downloads`; `check_runs_off_the_ui_thread`.
- [ ] **Step 2–4:** FAIL → implement → PASS → gate (Windows clippy: the system-dictionary paths are Linux-only).
- [ ] **Step 5: Commit** `feat(app): dictionaries from the system or downloaded on demand`.

### i18n 33: `flaxative-ui` the composer's context menu

**Depends on:** 30, 31 · **Crates:** `flaxative-ui` · **Size:** M · spec §8.6

**Files:** Create `src/screens/main/composer/context_menu.rs`, `tests/composer_context_menu.rs`. Modify `screens/main/composer/{mod.rs,edit.rs}` (the right-click, the word under the pointer, replacing a range), `docs/parity/textchat.md` (new rows), README, `CHANGELOG.md`.

Strings, word for word (`TextareaContextMenu.tsx:29-99`): "Add to dictionary"; "Remove from dictionary"; "Cut"; "Copy"; "Paste"; "Select all"; "Spellcheck"; "Enabled"; "Detect while typing"; "Languages"; "{productName} spellcheck settings…".

- [ ] **Step 1: Failing tests:** `right_click_on_a_misspelled_word_lists_six_suggestions`; `a_suggestion_replaces_the_word_and_keeps_the_cursor_after_it`; `add_to_dictionary_emits_add_word_and_clears_the_mark`; `a_personal_word_offers_remove`; `cut_and_copy_are_disabled_without_a_selection`; `the_submenu_toggles_enabled_and_detect`; `languages_lists_selected_and_available`; `settings_item_opens_language_at_spellcheck`; `no_undo_redo_or_send_button_rows`; `the_edit_box_has_the_menu_too`.
- [ ] **Step 2: Scenes:** `composer_context_menu_suggestions`, `composer_context_menu_spellcheck`.
- [ ] **Step 3–5:** FAIL → implement → PASS → gate.
- [ ] **Step 6: Commit** `feat(ui): the composer's context menu with spelling suggestions`; CHANGELOG Other: "Right-click in the message box for spelling suggestions, cut, copy and paste. (#1240)".

### i18n 34: `flaxative-ui` the spellcheck settings section

**Depends on:** 10, 30, 31 · **Crates:** `flaxative-ui` · **Size:** M · spec §8.7

**Files:** Create `src/screens/settings/spellcheck.rs`, `tests/spellcheck_settings.rs`. Modify `screens/settings/{language.rs,mod.rs,search.rs}`, tests and docs of the suite, `CHANGELOG.md`.

Strings, word for word (`LanguageTab.tsx:125-183, 631, 820-828`): "Spellcheck"; "Enable spellcheck"; "Languages"; "Detect while typing"; "Pick one or more dictionaries. Words from any selected dictionary are accepted, which is useful for multilingual chats."; "Personal dictionary"; "Add a word…"; "Add"; 'Remove "{word}" from dictionary'; "No personal words yet."; the client's own "Installed", "Downloading… {percent}%" and "Couldn't download. Try again.".

- [ ] **Step 1: Failing tests:** `the_section_is_under_date_format`; `off_hides_languages_and_dictionary`; `detect_on_hides_the_grid`; `the_grid_lists_the_44_tags_with_native_names`; `a_click_toggles_and_ensures_the_dictionary`; `downloading_shows_percent_and_failed_offers_retry`; `add_word_on_enter_and_on_the_button`; `remove_word`; `no_engine_choice_is_drawn`; `search_finds_spellcheck_rows`.
- [ ] **Step 2: Scenes:** `settings_spellcheck_manual` (+ `light_`); `settings_language_full` is redrawn by the main session with the section in it.
- [ ] **Step 3–5:** FAIL → implement → PASS → gate.
- [ ] **Step 6: Commit** `feat(ui): spellcheck settings, languages and the personal dictionary`; CHANGELOG Highlights: "Spellcheck in the message box, in the languages you choose, with your personal dictionary. (#1240)".

---

### i18n 35–38: the client's own strings, by locale group

**Depends on:** 28 · **Crates:** `crates/flaxative-i18n/locales/own/` only · **Size:** L each (translation, no code) · spec §15 D6 · groups in Decision 9

For each locale of the group, write `own/<locale>.po` from `own/TODO.pot`: every entry translated, arguments and tags kept, plural branches for the language's categories, the product name and key names left as they are. Follow the terms of the same locale's `upstream/<locale>.po` (find the term there before inventing one). Header: `# Machine translated for Flaxative, not reviewed by a native speaker.`

- [ ] **Step 1:** Build a glossary per locale from `upstream/<locale>.po` for the 100 most frequent nouns of `TODO.pot` (community, channel, stream, overlay, shortcut…).
- [ ] **Step 2:** Translate; `cargo xtask i18n check` validates every entry.
- [ ] **Step 3:** A second pass reads each file against its glossary and `source.pot`'s neighbours for consistency; report the 20 least certain entries per locale.
- [ ] **Step 4: Commit** `i18n(own): the client's own strings in <locales>`. Task 35 holds French: its report goes to Charles before the wave merges. Task 38 adds the CHANGELOG line (Other): "Flaxative's own settings and messages are translated too (machine translated, corrections welcome). (#1240)".

### i18n 39: acceptance checklist, parity and documents

**Depends on:** all · **Crates:** docs only, and `apps/flaxative/tests` if a gap turns up · **Size:** S

**Files:** Create `docs/acceptance/i18n.md` (spec §2's fifteen items as Charles's steps, each with what to look for). Modify `docs/parity/usersettings.md` (:68, :69, :72, :222, :255), `docs/parity/textchat.md` (:197 and the new composer rows), `docs/parity/settings.toml` (`language-locale`, `language-spellcheck`, notes naming the screenshots), the Settings spec §4.2 (a line pointing here), the program overview row 17 (this spec's link), `crates/*/README.md` where the answer changed; a `follow-up` issue for mirrored right-to-left layout, one for the operating system's spellchecker on Windows, one for spellcheck in single-line fields, one for mirroring the dictionaries on the instance; a comment on #1240 through `tools/fj.sh` with the links (the main session's step).

- [ ] **Step 1:** Each checklist item names the test that covers it or says "Charles only" (3 the web app, 8 real fonts, 11 the web desktop app, 12 a real download).
- [ ] **Step 2:** Gate (`cargo xtask parity-check` is part of it).
- [ ] **Step 3: Commit** `docs: interface language and spellcheck acceptance checklist and parity`.

---

## Self-review notes

- Spec coverage: §0/§1 → Tasks 10, 28, 31–34; §2 → Task 39 (and the runtime tests of Tasks 8 and 32); §3.1 → 1, 2, 3; §3.2, §3.3 → 1, 6, 8; §3.4 → 5, 6, 7; §3.5 → 10; §3.6 → 5, 29–34; §4 inventory → the scopes of 11–27; §5.1, §5.2 → 1, 3; §5.3 → 2 and the recipe; §5.4 → 1, 3, 28; §5.5 → 6, 8; §5.6 → 10, 16; §6 → 7; §7.1, §7.2 → 9, 28; §8.2, §8.3 → 29, 32; §8.4 → 5, 30; §8.5 → 31, 32; §8.6 → 33; §8.7 → 34; §10 → 1, 3, 4 and each task's tests; §11 → 10, 28, 31, 33, 34; §12 → 39; §13 deviations → 6 (machine language, failed write), 9, 29, 32, 33; §14 risks → the "check first" and "measure first" steps of 4, 7, 9, 29, 31; §15 D6 → 35–38.
- Names used across tasks: `msg!`, `t`, `tc`, `tf!`, `t_rich`, `Args`, `Part`, `with_language`, `set_language`, `LOCALES`, `resolve_locale`, `RegionalFormat`, `SpellcheckPrefs`, `LanguageAction`, `Effect::ApplyLanguage`, `formatting_locale`, `FormatLocale`, `format::{number, list, compare}`, `Speller`, `NoSpeller`, `DictionaryStatus`, `Checker`, `PACKAGES`, `package_for`, `unmigrated.toml`, `not-text.toml`, `fixtures/golden-text/`.
- Every stop-and-report in the plan: more than 30 scenes skipped by the ledger (Task 4); ICU data above the bar after reduction (Task 7); fonts above 8 MB after dropping a weight (Task 9); the spell engine's bar missed (Task 29); the squiggle fallback also failing (Task 31); a migration task that believes a test must change.
- What the plan leaves to the main session: cutting and merging `feat-i18n`; drawing goldens; `extract` and `sync` at each wave's close; the comment on #1240.
