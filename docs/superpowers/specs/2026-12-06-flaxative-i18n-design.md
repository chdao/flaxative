# Flaxative — Interface language and spellcheck design (sub-project 17)

Date: 2026-12-06. Status: **Draft; Charles asked for the sub-project and is not asked again
before implementation starts.** Every open question has a recommended answer that the plan
builds on. They are listed in §15, and Charles may override any of them.
Tracking issue #1240 ("User settings follow-up 17: Interface language and spellcheck").
Proposed in the Settings spec §4.2 (`2026-11-22-fluxer-native-settings-design.md:349-353`) and
row 17 of the program overview (`2026-11-11-fluxer-native-program-overview.md:72`).

Decisions are marked like this:
- **[Charles]**: Charles decided it, and it is binding.
- **[our call]**: this design chose it. Charles may overrule it; each one is in §15 with the
  alternative it was weighed against.

Paths:
- "Original" means the web client and the desktop shell of Charles's fork (`charles/fluxer` on
  the Forgejo), read only at its `main`, commit `92fbde20e` (2026-12-04). Paths written
  `fork:` start at the repository root; paths without a prefix start at
  `fork:fluxer_app/src/features/`. An older checkout of the fork (`ba98441b4`) has 34 locales
  and no in-app dictionaries; this design follows `92fbde20e`.
- Client paths are relative to `origin/settings` at `fc44a419e`.

Evidence: every claim about the original or the client was read in the source at those
commits, or counted by a script over it (the counts say so). Things nobody could verify
without building or running something are marked *(unverified)* and listed again in §14.

---

## 0. Decided

Charles, 2026-12-06 **[Charles]**:

- **The sub-project is to be done**: the interface in the original's languages, regional
  formats, and spellcheck in the composer.

Set by the assignment that passed his request on (main session, 2026-12-06), and binding
for this design unless he says otherwise:

- **The original's translations are reused.** Both projects are AGPL-3.0-or-later
  (`LICENSE`, `Cargo.toml:22`; the fork's catalogues carry no other notice), and the client's
  English strings were copied from the original's English source.
- **English output does not move while strings are migrated.** No existing golden image
  changes during the migration, and a test proves it (§10).
- **The work is phased** so that string migration runs as parallel tasks split by area.

### Six findings that change the picture (read before §5)

1. **The original's catalogue is keyed by the English text**, so the client's strings are
   already its keys. The catalogues are gettext PO files written by Lingui
   (`fork:fluxer_app/lingui.config.js`, `@lingui/format-po`): `msgid` is the English source,
   `msgctxt` tells apart 234 entries that read the same in English, and there are no
   explicit ids. Of the client's 1,621 string constants in `flaxative-ui`, **1,315 (81 %)**
   are a `msgid` of the original, character for character; in `flaxative-core`, 405 of 557
   (73 %) (§4.1). No id table has to be invented, and no mapping has to be maintained.
2. **The client's strings are `const`s, and the tests name them.** There are 1,736
   `const …: &str` declarations in `flaxative-ui/src` and 603 in `flaxative-core/src`; the UI
   tests refer to such constants about 2,250 times and hold about 5,300 text literals of
   their own (§4.2). A design that changes the constants' type or the English text breaks
   thousands of test lines. This design keeps both (§5.1).
3. **Of the 44 locales, 34 are translated and 10 are nearly empty.** `be`, `bn`, `ca`, `fil`,
   `lv`, `pt-PT`, `sk`, `sl`, `sq` and `tok` have 47 of 8,887 messages each (0.5 %); the other
   33 non-source locales have 8,843 (99.5 %). The original lists all 44 (§3.2).
4. **The original's desktop app has its own Hunspell engine with dictionaries downloaded on
   demand**, and on Linux it never uses Chromium's spellchecker
   (`fork:fluxer_desktop/src/main/Spellcheck.ts:109-111, 703`). 39 dictionary packages are
   pinned by version, size and SHA-256 (`SpellcheckDictionaries.ts`) and fetched from
   `https://fluxerstatic.com/desktop/spellcheck/dictionaries/<package>@<version>/index.{aff,dic}`
   (`Spellcheck.ts:98-101, 203-209`). That URL answers today (checked with a `HEAD` for
   `dictionary-en@4.0.0/index.aff`: 200, 3,086 bytes, the pinned size). The client can use
   the same files and the same checksums (§8.3).
5. **The composer has no context menu, and iced's editor cannot underline.** The message
   list has a context menu; the composer has none (`screens/main/composer/`). iced's
   `text_editor` formats by colour and font only (`composer/highlighter.rs:7`). Suggestions
   and squiggles are new UI, not a switch to turn on (§8.5, §8.6).
6. **iced has no layout direction.** Text is shaped by cosmic-text, which handles
   right-to-left runs, but rows, paddings and alignments are written left-to-right in every
   view. Mirroring the layout for `ar` and `he` is a sub-project of its own size (§7.2).

## 1. Goal

The client speaks the language the user chooses, among the original's 44 locales, with the
original's translations. Dates, times, numbers and lists follow the chosen regional format.
The composer marks misspelled words and offers corrections, with the original's dictionaries.

- Settings → Language gains "Interface language" and "Regional format" above the existing
  "Time format" and "Date format", and a "Spellcheck" section under them.
- A change of language shows at once, without a restart.
- The choice is written to the account's `locale` (and `regional_format`), as the original
  writes it, so the web app and the server's e-mails follow.
- In English nothing changes: not a string, not a pixel.

### Non-goals

- **Mirrored layout for right-to-left locales** **[our call]** (§7.2, D8). Arabic and Hebrew
  are offered, their text runs right to left, and the layout stays as it is. The rest is a
  follow-up issue.
- **New languages or a translation platform.** The original's "Help translate" notice links
  out, as there (§5.6).
- **The operating system's spellchecker** (Windows `ISpellChecker`) and the original's
  "Spellcheck engine" choice **[our call]** (§8.2, D10). One engine is built.
- **Spellcheck in single-line fields.** The original lets Chromium check every editable
  field; here the composer and the inline edit box are checked (§8.5).
- **Translating message content**, the "translators" of the parity remainder (#1243).
- **Bundling CJK and Korean fonts** **[our call]** (§7.1, D9).

## 2. Acceptance

Charles's checks, on Linux and on Windows unless a line says otherwise:

1. Settings → Language shows "Interface language" with the current language, its native
   name and flag. Choosing "Français" turns the settings, the sidebar, the composer and the
   menus French at once. Choosing "English (US)" turns them back.
2. After a restart the client starts in the chosen language from the first frame, the login
   screen included.
3. The web app, signed in to the same account, shows the same language after the change
   (`locale` reached the server).
4. A fresh profile on a French system starts in French before any sign-in.
5. With "Français": a message from today reads "Aujourd'hui à 14:30"; the member count reads
   with French plural forms; a number above 999 is grouped the French way.
6. "Regional format" set to "English (United Kingdom)" with the interface in English writes
   dates day first, 24-hour. "Time format" and "Date format" still override it.
7. With "العربية": Arabic text is shaped and runs right to left in its lines; the layout is
   not mirrored (known, §7.2).
8. With "ไทย" and "हिन्दी" the interface has no missing-glyph boxes on a machine without
   extra fonts.
9. The settings search finds "Notifications" by its French name and still by its English one.
10. In the composer, a misspelled English word gets a wavy underline within a second of the
    last key. Right-click on it lists up to six corrections; choosing one replaces the word.
11. "Add to dictionary" removes the underline; the word shows under "Personal dictionary" in
    Settings → Language → Spellcheck and, after a moment, in the web desktop app of the same
    account.
12. Choosing "Français" among the spellcheck languages downloads its dictionary (a progress
    line, then "Français" checked); French words stop being underlined. With "Detect while
    typing" on, a French sentence is checked in French without any choice.
13. Nothing is underlined inside a code span, a URL, a mention or an emoji shortcode.
14. With the network cut, spellcheck works for English and for any dictionary already
    downloaded or installed with the system.
15. In English, no screenshot of `docs/screenshots/` differs from before.

## 3. The original, pinned down

### 3.1 The catalogue

- **Tooling**: Lingui 5 with the SWC plugin; `sourceLocale: 'en-US'`; catalogues at
  `i18n/locales/<locale>/messages.po`, compiled to `messages.mjs` (git-ignored)
  (`fork:fluxer_app/lingui.config.js`, `fork:fluxer_app/package.json:35-39`).
- **Size** (counted): 8,887 entries and 8,806 distinct `msgid`s per locale; a `messages.po` is
  2.4 to 2.6 MB with its comments and source references.
- **Syntax**: ICU MessageFormat. 372 messages have `plural`, one has `select`, none has
  `selectordinal`. 139 hold numbered tags (`<0>…</0>`) that stand for a link or an emphasis.
  Arguments are named (`{count}`, `{productName}`) or positional (`{0}`, where the source
  held an expression; the PO comment says which, `#. placeholder {0}: guild.member_count`).
  `#` in a plural branch is the number, formatted for the locale.
- **Plural categories differ by language** and the translations use them:
  `{count, plural, one {# j} many {# j} other {# j}}` (French, `messages.po:1367`).
- **Comments for translators** ride with most entries (`#.`). They are not needed at run time.

### 3.2 The locales

`fork:packages/constants/src/Locales.ts` and `user/utils/LocaleUtils.ts:190-236`. 44 codes:
`ar be bg bn ca cs da de el en-GB en-US es-419 es-ES fi fil fr he hi hr hu id it ja ko lt lv
nl no pl pt-BR pt-PT ro ru sk sl sq sv-SE th tok tr uk vi zh-CN zh-TW`. Each has an English
name that is itself a message ("French"), a native name ("Français"), and a flag emoji or
none (`ar`, `be`, `ca`, `es-419`, `tok` have none; `ar` has an image).

Translated (counted, non-empty `msgstr`): the 33 locales of the older list, 8,843 of 8,887
each. Nearly empty, 47 each: `be bn ca fil lv pt-PT sk sl sq tok`.

### 3.3 Choosing and syncing the language (`fork:fluxer_app/src/app/I18n.ts`, `LocaleUtils.ts`)

- **At start** (`detectPreferredLocale`, `I18n.ts:167-185`): a forced locale, else the one
  stored locally (`I18N_CHOSEN_LOCALE`), else the desktop's native locale, else the
  browser's, else `en-US`.
- **Resolution** (`resolveLocale`, `I18n.ts:104-146`): exact code; `zh-Hant`, `zh-HK`,
  `zh-MO` → `zh-TW`, `zh-Hans` → `zh-CN`; language plus region when listed; `pt-*` other
  than `BR` → `pt-PT`; then the table `en → en-US, es → es-ES, nb/nn → no, pt → pt-BR,
  sv → sv-SE, tl → fil, zh → zh-CN`; then the first listed code of that language.
- **Change** (`setLocale`, `LocaleUtils.ts:251-287`): load the catalogue, then
  `PATCH /users/@me/settings {locale}`; if the request fails, go back to the previous
  language. The account's `locale` arriving from the server is applied the same way.
- **Direction**: `ar`, `he` (and `fa`, `ur`) are right-to-left
  (`i18n/utils/LocaleDirection.ts`); the document gets `dir="rtl"` (`I18n.ts:186-192`).
  Inserted names are wrapped in bidi isolates (`i18n/utils/BidiIsolate.ts`).

### 3.4 Formats

- **Regional format** (`Locales.ts:57-167`): the account's `regional_format` is `null` ("Same
  as language"), `"system"` or one of 72 listed tags (`ar-AE` … ), matching
  `^(?:system|[a-z]{2,3}-(?:[A-Z]{2}|\d{3}))$`. The formatting locale is the language, the
  system's locale, or the tag (`resolveRegionalFormatLocale`, `:155-167`); a tag `Intl` does
  not know falls back to `en-US`.
- **What follows it**: dates and times (`Intl.DateTimeFormat` through luxon), numbers
  (`Intl.NumberFormat`), lists ("a, b, and c", `Intl.ListFormat`), sorting
  (`Intl.Collator`) (`i18n/utils/IntlCache.ts`).
- **"Time format" and "Date format"** override the regional format, as built in Settings
  10–12 (`crates/flaxative-core/src/time/format.rs`).

### 3.5 The Language page (`user/components/modals/tabs/LanguageTab.tsx`)

| Row | Control | Text |
|---|---|---|
| Interface language (`:543-577`) | searchable combobox; each option: flag, name, native name, code | "Search languages…", "Select interface language", "{languageName} flag"; under it "Help translate {PRODUCT_NAME} into your language on weblate.fluxer.tools." and "Don't see your language?" |
| Regional format (`:579-588`) | searchable combobox: "Same as language", "System format", then the 72 tags by name, each with a sample | "Search formats…", "Select regional format", "Dates, times and numbers follow this format. Prices stay in the currency of your billing country." |
| Time format, Date format | radio groups | built (Settings 12) |
| Spellcheck (`:625-846`) | see §3.6 | |

### 3.6 Spellcheck

**State** (`messaging/state/Spellcheck.ts`): `enabled` (default on), `engine`
(`auto`/`hunspell`/`system`, default `auto`), `autoDetect` (default on), `languages`,
`personalDictionary`. It is the synced-preferences block `SpellcheckSettings spellcheck = 101`
(`fork:packages/schema/proto/fluxer/user/preferences/v1/preferences.proto:39, 61-67`):
`enabled = 1`, `languages = 2`, `personal_dictionary = 3`, `auto_detect = 4`, `engine = 5`.

**Engine** (`fork:fluxer_desktop/src/main/Spellcheck.ts`):
- Hunspell compiled to WebAssembly (`hunspell-asm`), or the system's libhunspell through a
  native module on Linux, with dictionaries found on the system
  (`fork:fluxer_desktop/native/system-hunspell`).
- "Recommended" (`auto`): on Linux, the system's dictionaries first, then the in-app ones
  (`:653-658`). Chromium's spellchecker is never used on Linux (`:110, 703`).
- A word is correct if **any** loaded dictionary accepts it (`checkWords`, `:920-938`).
  Suggestions are gathered across dictionaries, at most 12 (`:939-957`); the menu shows 6.
- Built-in accepted words: "Fluxer", "fluxer", "Hampus" (`:108`). Personal words are added
  to every loaded dictionary (`:364-366, 884-915`).
- **Detect while typing**: `franc-min` over the first 2,000 characters of the draft, at
  least 3 characters, among the 36 languages that have a dictionary (`:105-107, 460-528`);
  for English, `en-GB` when the system prefers it, else `en-US`.

**Dictionaries** (`SpellcheckDictionaries.ts`): 39 packages (the `dictionary-*` npm packages,
`index.aff` and `index.dic`) for `be bg ca cs da de el en en-gb eo es et eu fa fo fr gl he hr
hu is it ko lt lv nb nl pl pt pt-pt ro ru sk sl sr sv tr uk vi`; 44 language tags map to them
(`en-US → dictionary-en`, `no → dictionary-nb`, …, `:293-339`). The `.dic` files total
131.5 MB; English is 0.55 MB, Greek 19.4 MB. Download: 15 s timeout, retries after 5, 15 and
45 s, size and SHA-256 checked, cached per package and version (`Spellcheck.ts:98-104`).

**Settings** (`LanguageTab.tsx:625-846`): "Enable spellcheck"; "Spellcheck engine"
(Recommended / In-app dictionaries / Operating system); "Languages": "Detect while typing",
and when off, "Pick one or more dictionaries. Words from any selected dictionary are
accepted, which is useful for multilingual chats." with a grid of native names and tags;
"Personal dictionary": "Add a word…", "Add", each word with 'Remove "{word}" from
dictionary', "No personal words yet.".

**The composer's context menu** (`channel/components/textarea/TextareaContextMenu.tsx`): on
a misspelled word, up to 6 suggestions, then "Add to dictionary" or "Remove from
dictionary"; "Undo", "Redo"; "Cut", "Copy", "Paste", "Select all"; a "Spellcheck" submenu
("Enabled", the three engines, "Detect while typing", "Languages", "{productName} spellcheck
settings…"); then "Show send button".

## 4. What Flaxative has (inventory)

### 4.1 Strings

Counted by a script over non-test code: a literal counts as text when it has two letters and
either starts with a capital or contains a space; logs, asserts and attributes are left out.
The numbers are estimates of that kind, except the `const` rows, which are exact matches of
`const NAME: &str = "…";`.

| Crate | Text-like literals | Files | `const …: &str` texts | of them a `msgid` of the original |
|---|---|---|---|---|
| `flaxative-ui` | 3,780 (3,037 distinct) | 249 | 1,621 | 1,315 (81 %) |
| `flaxative-core` | 3,301, of which 948 are time-zone names (`profile_edit/time_zones.rs`) | 147 | 557 | 405 (73 %) |
| `flaxative-platform` | 1,144, nearly all key names, D-Bus names and logs; about 100 shown to the user (tray, notifications, desktop entry) | 75 | 79 | 5 |
| `apps/flaxative` | 465, nearly all logs and diagnostics; about 30 shown | 31 | 11 | 0 |

By area in `flaxative-ui` (literals): settings 1,606 (of which the search keywords 462,
keybinds 209, voice and video 166); main screen 1,211 (modals 136, threads 84, DMs 75,
screen share 75, forum 74, soundboard 74, composer 72, message actions 71); entity settings
214; login, register, forgot and startup 239; widgets and message content about 300.
In `flaxative-core`: invites 142, permission texts 131, social 116, members 99, settings
tabs 86, streams 76, keybinds 74, system shortcuts 64, template import 53, system messages 52.

How the strings are written:
- **`pub const NAME: &str = "…";` beside the widget**, with a doc comment naming the
  original's descriptor (`screens/settings/search.rs:59-70`). This is the rule since the
  first plans, and most strings follow it.
- **`const fn label(self) -> &'static str`** over an enum
  (`crates/flaxative-core/src/settings_tabs.rs:78-86`), and arrays of strings
  (`chat/system_text.rs:17-35`, the 17 welcome messages).
- **Hand-written plurals and lists** in functions that return `String`
  (`search.rs:77-91` "Found N result(s) in M categor(y|ies)"; `system_text.rs:46-70`, call
  durations joined as an English list).
- **Sentences in pieces**, where the original has one message with tags: `EDIT_HINT:
  [&str; 5] = ["Escape to ", "cancel", " • ", "Enter to ", "save"]`
  (`widgets/composer.rs:36`), `" has left the group."` after a name. About 10 such pieces in
  the UI and under 200 in the core (counted as literals that begin or end with a space).
- **Texts that are not in the original** (the 19 % and 27 %): the client's own features
  (overlay, capture devices, hardware encoder, system shortcuts, multiple accounts, banners,
  community tags) and a few strings that differ by a character.

### 4.2 What depends on the strings

- **The settings search.** `screens/settings/search.rs:108` builds its index at run time
  from the panels the pages are drawn from, so a row is found by the label the page shows.
  `search_keywords.rs` holds the original's hand-written keywords, 462 literals, **keyed by
  the row's English label** (`for_label(label)`, `:15-20`); `tests/settings_search.rs` checks
  every key is a row of the index. Matching is `flaxative_core::settings_search`.
- **The tests.** `crates/flaxative-ui/tests`: 204 files, 140,944 lines; about 5,300 text
  literals; about 2,250 references to a constant of the source (`module::NAME`); 560 calls
  of the headless harness's `texts(…)` (`tests/headless/mod.rs:452`), which returns every
  text of a frame. `crates/flaxative-core/tests`: 195 files, 147,517 lines.
- **The screenshot suite.** 682 tests in `tests/screenshots.rs`, 674 golden images in
  `fixtures/golden/`, compared with a tolerance of 0.5 % of the pixels
  (`src/testing/mod.rs:112-114`). A changed word can pass under that tolerance, so pixels
  alone do not prove that English did not move (§10).
- **Read aloud** reads `UserSettings::locale()` to choose a voice (`read_aloud/machine.rs:376`)
  and narrates with the system-message texts.

### 4.3 What exists to build on

- **The account's settings** are kept as the server's JSON (`fluxer-proto/src/models/
  settings.rs:34`); `locale()` exists (`:104`); `regional_format` is listed as not read
  (`:49-50`). `Identify` sends `locale` and `system_locale`, both `"en-US"` today
  (`apps/flaxative/src/runtime.rs:4427-4428`).
- **Synced preferences**: `fluxer-proto/src/prefs/` rewrites single fields of the protobuf
  snapshot and keeps every other byte; field 101 is not read yet.
- **Machine settings** (`flaxative-core/src/machine/settings.rs:43`): the place of what
  belongs to the installation, not to an account (multi-instance spec §5.2).
- **The time formatter** (`flaxative-core/src/time/format.rs`): one module writes every time
  and date, in `en-US` forms, following `time_format` and `timestamp_format`.
- **Fonts**: IBM Plex Sans and Mono as "Fluxer Sans" and "Fluxer Mono", twelve files
  (`crates/flaxative-ui/src/theme/fonts.rs`). They cover Latin, Cyrillic and Greek. The fork
  also ships Arabic, Bengali, Devanagari, Hebrew and Thai (Looped) builds of Plex, 2.6 MB of
  WOFF2 together, and JP, KR, SC and TC, 90 MB together (`fork:packages/fonts/files/`).
- **A downloader**: `flaxative-platform::update::download::Downloader`, resumable, with
  SHA-256, progress and cancellation; read aloud downloads its voice model with it
  (`apps/flaxative/src/speech_rt.rs`).
- **Vendored text crates**: `third_party/cosmic-text` (0.15.0, one patch for mixed-direction
  lines, #1363) and `third_party/iced_widget` (0.14.2, the clipboard keys). A change to the
  editor is possible in the tree.
- **Already in `Cargo.lock`**: `icu_locale_core`, `icu_provider`, `icu_collections`,
  `icu_normalizer`, `icu_properties` (through `url`), `sys-locale` (transitive), `zstd`
  (the gateway), `sha2`, `unicode-segmentation`, `unicode-bidi`. `cargo deny` allows
  MPL-2.0 (`deny.toml:85`).

## 5. The design: strings

### 5.1 English is the key; constants keep their type **[our call]** (D1)

A new crate, **`flaxative-i18n`**, with no I/O (§9). The source text is the message's
identity, as in the original's catalogue.

```rust
// Marks a literal as a message. Expands to the literal itself, so it works in a `const`,
// a `static`, an array and a `match` arm. The extractor finds it.
pub const TIME_FORMAT: &str = msg!("Time format");
pub const NEW: &str = msg!(ctx: "forum-card-footer", "{count, plural, one {# new} other {# new}}");

// The text in the current language. In English, `source` itself.
pub fn t(source: &'static str) -> &'static str;
pub fn tc(context: &'static str, source: &'static str) -> &'static str;

// A message with arguments (ICU MessageFormat, §5.3).
tf!(FOUND, resultCount = results, categoryCount = categories)  // -> String

// A message with numbered tags, for a link or an emphasis inside a sentence.
pub fn t_rich(source: &'static str, args: &Args<'_>) -> Vec<Part>;   // Text(String) | Tag(u8, Vec<Part>)
```

Why this shape:

- **A constant stays `&'static str` and keeps its English value.** Every test that names it
  or repeats its text still compiles and still passes. `msg!` adds nothing at run time.
- **`t` returns `&'static str`.** A catalogue, once loaded, is never freed (at most 44 exist,
  about 0.3 MB each), so a translated string lives as long as the program. A function that
  returned `&'static str` (`fn label(self)`) still does, and its callers do not change.
- **In English `t(s)` is `s`**, the same pointer: no catalogue is loaded and none can alter
  the text. Byte-identical English is true by construction for every plain string.
- **The rule for authors**: a `const` holds source text, and whoever displays it calls `t`.
  A function that returns text to display translates it itself (`label()` returns
  `t(msg!("Your account"))`); it stops being `const fn`.

Rejected:
- *Ids instead of text* (Fluent-style keys): every one of about 6,000 sites gets a new name,
  the original's catalogues need a mapping, and the tests lose their readable text.
- *A `Msg` type for constants*: about 2,250 test references and every `text(NAME)` break.
- *Passing a catalogue handle through every view and selector*: thousands of signatures;
  see §5.2 for what is done instead.

### 5.2 One language per process, set from outside **[our call]** (D2)

`flaxative-i18n` holds the active catalogue in a process-wide atomic pointer. `t` reads it.

- Only `apps/flaxative` sets it (`flaxative_i18n::set_language`), at start and when the
  machine's language changes (§5.5). `flaxative-core` and `flaxative-ui` only read it.
- **Tests are not affected by each other.** A thread-scoped override
  (`flaxative_i18n::with_language(locale, || …)`) takes precedence over the process value,
  and a test thread that sets nothing reads English whatever another test does. No test
  sets the process value; `cargo xtask i18n check` refuses a call to `set_language` outside
  `apps/flaxative`.
- This is state the reducers do not own. It is written down as such in `CLAUDE.md`'s crate
  rules: the core stays free of I/O, clocks and randomness, and its output depends on the
  store **and the language**, which is fixed for the length of a test.
- **Text already stored keeps its language** until it is produced again: a toast on screen,
  an error under a field. Views and selectors are computed on every frame and follow at
  once. Migration tasks move translation to the latest point where that is cheap, and never
  store translated text in settings or drafts.

### 5.3 Messages with arguments

A small ICU MessageFormat implementation in `flaxative-i18n`, covering what the original's
catalogue uses and nothing else: named and positional arguments, `plural` (with `=N`,
`zero one two few many other`, `offset` not used), `select`, `#`, apostrophe quoting, and
numbered tags `<0>…</0>`.

- **Plural rules** come from ICU4X (`icu_plurals`), by the interface language.
- **`#`** is the number formatted for the regional format (§6).
- **A translation that does not parse, or names an argument the source lacks, is not
  used**: the English source is shown. `cargo xtask i18n check` finds these at build time,
  so it should never happen in a release; server data and catalogue data never panic the
  client.
- **Hand-written plurals and lists are replaced** by the original's message when it has one
  (`"Found {resultCount, plural, one {# result} other {# results}} in {categoryCount,
  plural, one {# category} other {# categories}}"`, `messages.po:17640`). The function keeps
  its name, its signature and its unit tests, which pin the English output.
- **Sentences in pieces are joined** into the original's one message with tags, drawn with
  `t_rich`. In English the pieces drawn are the same pieces.
- Where the English result of the original's message would differ from what the client
  writes today (a number above 999 grouped, a different word), **the migration keeps
  today's text** by keeping the client's own message, and opens a `parity` issue. Nothing
  visible changes inside a migration task.

### 5.4 The catalogues: vendored as PO, compiled at build time, embedded **[our call]** (D5)

- **Extraction.** `cargo xtask i18n extract` scans `crates/` and `apps/` for `msg!`, `tf!`
  and the context forms, and writes `crates/flaxative-i18n/locales/source.pot`.
- **Sync.** `cargo xtask i18n sync --from <a checkout of the fork>` reads the fork's 43
  non-source `messages.po`, and for each locale writes
  `crates/flaxative-i18n/locales/upstream/<locale>.po` with **only the messages the client
  uses**, without comments and references. Its header records the fork's commit. Estimated
  at 3,000 to 3,500 messages and about 0.3 MB per locale, 10 MB for the 33 translated ones
  *(estimate from §4.1's match counts)*. The fork's catalogues are never copied whole
  (88 MB).
- **The client's own strings** live in `locales/own/<locale>.po`, which `sync` never
  touches. Lookup order: `own`, then `upstream`, then English. `own` can therefore also
  correct an upstream translation.
- **Compilation.** `flaxative-i18n`'s `build.rs` reads the PO files, validates them and
  writes one compressed table per locale (zstd, already a workspace dependency), embedded
  with `include_bytes!`. About 3 MB in the binary *(estimate)*. No binary catalogue is
  checked in.
- **Loading.** On the first use of a locale its table is decompressed into a hash map from
  (context, source) to translation and kept for good. A lookup is one hash of a short
  string; a frame does a few thousand at most.
- **Nothing is downloaded** for the interface language: the client must start in the user's
  language offline and before sign-in.
- **Who runs what.** Migration tasks only mark and wrap strings. `extract` and `sync` are
  run by the main session when a wave closes, so parallel branches never fight over the
  catalogue files (plan, Global Constraints).

### 5.5 Which language **[our call]** (D3)

The original has one account, so the account's `locale` is the language. The client can be
signed in to several accounts, so the language belongs to the machine:
`MachineSettings::language: Option<String>`.

1. **Start**: the machine's language if set; else the system's locale through
   `resolveLocale` (§3.3); else `en-US`. `FLAXATIVE_LANG` overrides both, for testing a
   language without changing a setting.
2. **First sign-in on a machine that never chose**: the account's `locale` is adopted, as
   the original applies it on hydration.
3. **The picker** writes the machine's language, applies it at once, and patches the
   `locale` of the account in view. If the request fails, the machine's language stays (the
   interface language is the user's choice on this machine; a deviation, §13), and a toast
   says the account was not updated.
4. **A `locale` change arriving from the server for the account in view** (made on another
   device) is adopted. A change for an account not in view is not.
5. `Identify` sends the language as `locale` and the system's locale as `system_locale`.

All 44 locales are listed, as in the original **[our call]** (D4); the ten nearly empty ones
show English almost everywhere, as they do there.

### 5.6 The Language page

Above "Time format" (`screens/settings/language.rs`), as §3.5:

- **Interface language**: a searchable dropdown (`widgets/form.rs`'s `dropdown`, with a
  search field added at its top), each option with flag, the name in the current language, the native name and the code. The
  search ignores case and accents and matches name, native name and code. `ar`'s flag image
  and the options without a flag follow the original. Under it, the "Help translate" line
  with its link (opened in the browser) and "Don't see your language?" when the instance
  gives a help URL.
- **Regional format**: "Same as language", "System format", then the 72 tags sorted by
  their name in the current language, each with the original's sample line. Writes
  `regional_format` (`null`, `"system"` or the tag) to the account in view; it is read from
  that account, as "Time format" is.
- The settings search finds rows by their translated label and keywords **and by the
  English ones** **[our call]** (D14), so a user who learnt the English names still finds
  them. Keywords stay keyed by the source label; the index translates label and keywords.

## 6. Formats

`flaxative-core::time::format` and a new `flaxative-core::format` (numbers, lists) take a
**formatting locale**: the account's `regional_format` resolved as §3.4 against the language
and the system's locale.

- **Library: ICU4X** (`icu` 2.x with compiled data: `icu_plurals`, `icu_decimal`,
  `icu_datetime`, `icu_list`, `icu_collator`) **[our call]** (D7). Its core crates are
  already in the tree. It is pure data and code, so it may live in the core.
- **Dates and times**: each of the formatter's texts ("Today at 2:30 PM", the day
  separator, the tooltip's long form, `<t:…>` styles) gets its form from the locale. The
  words ("Today at {time}") are catalogue messages; the date and time inside come from ICU.
  `time_format` and `timestamp_format` override as today.
- **`en-US` is pinned.** For the `en-US` formatting locale the formatter keeps the code path
  it has now, so every existing test and golden holds, and ICU serves the other locales. A
  test compares ICU's `en-US` output with the pinned path over a table of instants and
  lists the differences; they are documented, not fixed here.
- **Numbers**: grouping and decimal marks by locale. **Lists**: "a, b, and c" by locale.
  **Sorting** of the lists the original sorts with `Intl.Collator` (languages, regional
  formats): by locale.
- **Size bar**: the release binary may grow by at most 12 MB for ICU's data
  *(unverified what it is; the task measures it first)*. Above that, the data is built for
  the 44 locales and 72 regional tags only (ICU4X's data generator), a change inside the
  same task.

## 7. Scripts and direction

### 7.1 Fonts **[our call]** (D9)

- **Bundled**: the fork's Arabic, Hebrew, Thai (Looped), Devanagari and Bengali builds of
  Plex, in the weights the client uses (400, 500, 600, 700), converted to TrueType as the
  Latin ones were. About 2.6 MB as WOFF2; larger as TrueType *(unverified, measured by the
  task; bar 8 MB)*. They are registered as fallbacks of "Fluxer Sans", so mixed text keeps
  Plex for Latin.
- **Not bundled**: Japanese, Korean and Chinese. The fork's subsets are 90 MB. cosmic-text
  falls back to the system's fonts, which Windows always has and Linux desktops usually
  have. If the interface language is `ja`, `ko`, `zh-CN` or `zh-TW` and no installed font
  covers its script, the Language page says so under the picker ("Install a font for this
  language to see it correctly."), a client string.
- Screenshot goldens are drawn in a container without system CJK fonts, so localized scenes
  use French, German, Arabic and Thai (§11).

### 7.2 Right-to-left **[our call]** (D8)

Built:
- Text of an `ar` or `he` interface is shaped and ordered by cosmic-text as any Arabic or
  Hebrew message is today, and a text widget whose content is right-to-left aligns to the
  right edge of its own box *(unverified how iced's default alignment treats such a line;
  the fonts task checks and sets the alignment where needed)*.
- Names and other inserted values are wrapped in bidi isolates (`U+2068 … U+2069`) by the
  message formatter when the argument is text, as the original's `isolateBidi` does, so a
  Latin name inside an Arabic sentence does not reorder it.
- `flaxative_i18n::direction()` exists, for the follow-up.

Not built: mirroring rows, paddings, icons and alignments. Every view is written
left-to-right, and iced has no direction to flip. Doing it means a direction-aware layer
under every `row!`, estimated at ten or more tasks touching most view files, with a second
set of goldens. It gets its own issue (label `follow-up`), and the parity rows for `ar` and
`he` say "Partial: text only".

## 8. Spellcheck

### 8.1 What is built

The composer and the inline edit box mark misspelled words with a wavy underline; a
right-click opens a context menu with corrections and the dictionary actions; Settings →
Language → Spellcheck holds the switch, the languages and the personal dictionary. State is
the account's synced block 101, shared with the original's desktop app.

### 8.2 The engine **[our call]** (D10)

A new pure crate, **`flaxative-spell`**, over **`spellbook`** (a Rust port of Nuspell that
reads Hunspell `.aff`/`.dic`; MPL-2.0, which `cargo deny` already allows; no C++).

- Its first task is a go/no-go measurement on all 39 of the original's dictionaries: load
  time, memory, check time per word, and whether suggestions are usable *(unverified:
  `spellbook`'s suggestion quality and its coverage of every dictionary's affix features)*.
  **Bar**: at least 36 of 39 load and check correctly against a word list per language;
  English loads in under 300 ms; suggestions for a set of 50 English typos include the
  intended word in the first six for at least 40. If the bar is missed: Hunspell itself
  through bindings (a C++ build on both platforms, as libwebrtc and FFmpeg already are), a
  decision for Charles at that point (label `question`).
- **One engine.** The "Spellcheck engine" radio is not drawn. The synced `engine` value is
  kept as it is and never written. The operating system's checker on Windows is a
  follow-up.
- **API** (pure, no I/O):
  ```rust
  pub struct Dictionary { .. }                       // one .aff/.dic pair, parsed
  impl Dictionary { pub fn parse(aff: &str, dic: &str) -> Result<Self, ParseError>; }
  pub struct Checker { .. }                          // dictionaries + personal words + built-ins
  impl Checker {
      pub fn misspelled(&self, text: &str) -> Vec<Range<usize>>;   // byte ranges
      pub fn suggest(&self, word: &str) -> Vec<String>;            // at most 12, as the original
  }
  pub fn words(text: &str) -> Vec<Range<usize>>;     // what counts as a word (§8.5)
  pub fn detect(text: &str, among: &[Tag]) -> Option<Tag>;         // "Detect while typing"
  ```
- A word is correct when any loaded dictionary or the personal dictionary accepts it, or it
  is one of the built-in words. The built-ins are the original's plus the client's name.
- **Detection**: the `whatlang` crate (trigram detection, pure Rust) restricted to the
  languages that have a dictionary, over the first 2,000 characters, at least 3
  **[our call]** (D13). It replaces `franc-min`. English resolves to `en-GB` or `en-US` as
  the original does.

### 8.3 Dictionaries **[our call]** (D11)

In this order, per language tag:

1. **Bundled**: `dictionary-en` (en-US; 0.55 MB), so spellcheck works on the first run and
   offline. Its licence notice goes beside the fonts' notices.
2. **The system's**, on Linux: `.aff`/`.dic` pairs under `/usr/share/hunspell`,
   `/usr/share/myspell` and the `XDG_DATA_DIRS` equivalents, as the original's
   `system-hunspell` module finds them.
3. **Downloaded on demand** from the original's source:
   `https://fluxerstatic.com/desktop/spellcheck/dictionaries/<package>@<version>/index.aff`
   and `index.dic`, with the original's table of 39 packages (version, sizes, SHA-256)
   copied into the client. The host allow-list is that one host. Size and SHA-256 are
   checked before a file is used; a file that fails is deleted. Cached under
   `<data_dir>/spellcheck/<package>@<version>/`. Downloads use the existing `Downloader`.

A download starts when the user selects a language, or when "Detect while typing" detects
one for the third time in a session (so one foreign word does not fetch 19 MB of Greek).
While a dictionary downloads or after it fails, the language is simply not checked; the
settings page shows the state. Nothing blocks typing.

Privacy: a download tells that host which language the user writes in, as it does for the
original's desktop app. No text and no word ever leaves the machine.

### 8.4 State and sync

- `fluxer-proto::prefs` reads and rewrites block 101 member by member, as it does
  `accessibility` (1) and `privacy` (80): `enabled`, `languages`, `personal_dictionary`,
  `auto_detect`. `engine` and unknown members are copied untouched.
- `flaxative-core::settings::spellcheck` holds the account's values and the actions:
  `SetEnabled`, `SetAutoDetect`, `ToggleLanguage(tag)`, `AddWord(word)`, `RemoveWord(word)`.
  Words are trimmed, deduplicated and kept in order, as `normalizePersonal` does. Writes go
  through the settings queue like every synced preference.
- The account in view decides what the composer checks with.

### 8.5 Checking and squiggles

- **Service.** `flaxative-ui` defines `spell::Speller` (check a text, suggest for a word,
  the dictionaries' status), `apps/flaxative` implements it over `flaxative-spell` and the
  dictionary store and injects it, and the UI calls it only through `iced::Task::perform`
  **[our call]** (D12). It is a new sanctioned service in `CLAUDE.md`'s list, like
  `ImageLoader`: parsing a dictionary takes hundreds of milliseconds and suggesting takes
  tens, so neither may run in `view` or `update`. The draft's text is view state, which is
  why this does not go through the store.
- **When.** 300 ms after the last edit, the composer's text is sent with a revision
  number; an answer for an older revision is dropped. Only the focused composer is checked.
- **What is a word** (`flaxative_spell::words`): Unicode word segmentation; skipped are
  code spans and fences, URLs, mentions (`@name`, `#channel`, `<@id>`), emoji shortcodes
  (`:name:`), custom emoji, words with digits, and the word under the cursor while it is
  being typed. The composer's highlighter already knows the first four.
- **Drawing.** A transparent layer stacked over the editor, as the placeholder is
  (`widgets/composer.rs:251-281`): it lays out the same text with the same fonts, size, line
  height and width as a paragraph, asks it for the bounds of each misspelled range, and
  draws a wavy line under each in the theme's danger colour. It takes no input. The first
  step of its task checks that the paragraph and the editor wrap identically for the
  highlighter's fonts *(unverified)*; if they do not, the fallback is a patch to the
  vendored `iced_widget` editor that exposes the bounds of a range (documented in its
  `PATCHES.md`).
- Scrolling the editor moves the layer with it; a composer taller than its box clips it.

### 8.6 The composer's context menu

A right-click in the composer or the inline edit box opens a menu (the existing
`widgets/context_menu.rs`), as §3.6:

- on a misspelled word: up to 6 suggestions (a click replaces the word and keeps the cursor
  after it), then "Add to dictionary"; on a word of the personal dictionary: "Remove from
  dictionary";
- "Cut", "Copy", "Paste", "Select all" (disabled as the original disables them);
- "Spellcheck" submenu: "Enabled", "Detect while typing", "Languages" (the selected ones
  and those available without a download), "{productName} spellcheck settings…".

Not drawn: "Undo" and "Redo" (iced's editor has no history), the three engines, "Show send
button" (a parity-remainder setting). Each is a row in the parity table.

### 8.7 The settings section

Under "Date format": "Spellcheck" with "Enable spellcheck"; when on, "Languages" with
"Detect while typing" and, when that is off, the hint and a grid of the 44 tags (native
name, tag, a check box; a tag whose dictionary is downloading shows its percentage, one that
failed shows "Couldn't download. Try again." as a button); then "Personal dictionary" with
"Add a word…", "Add", the words with their remove buttons, or "No personal words yet.".
On Linux a tag served by a system dictionary is marked "Installed" (a client string).

## 9. Architecture

| Crate | Gains | I/O |
|---|---|---|
| `flaxative-i18n` (new) | `msg!`, `t`, `tc`, `tf!`, `t_rich`; the locale list, `resolve_locale`, `direction`; the embedded catalogues and their loader; the ICU message parser and formatter; the active language and the thread override; the pseudo-locale | none (embedded data; `build.rs` reads the PO files) |
| `flaxative-spell` (new) | `Dictionary`, `Checker`, `words`, `detect`, the dictionary table (39 packages) | none |
| `fluxer-proto` | `UserSettings::regional_format`, patch members `locale` and `regional_format`; prefs block 101 | none |
| `flaxative-core` | `MachineSettings::language`; the language rules (§5.5); `time::format` and `format` by locale; `settings::spellcheck`; selectors for the Language page; every string marked and translated | none |
| `flaxative-ui` | the Language page's new rows; the script fonts; the text ledger and pseudo run in `testing`; `spell::Speller`; the squiggle layer; the composer's context menu; every string marked and translated | only the sanctioned services, plus `spell::Speller` |
| `flaxative-platform` | the system's locale; the dictionary store (system dictionaries, downloads, cache); tray and notification texts translated | files, network (the dictionary host) |
| `apps/flaxative` | sets the language at start and on change; `spell_rt` implements `Speller`; `Identify`'s locales | the runtime |
| `xtask` | `i18n extract`, `i18n sync`, `i18n check`, `i18n ledger`, `i18n coverage` | files |

`flaxative-core` may depend on `flaxative-i18n` and `icu`: neither is on the list
`cargo xtask ci`'s core-isolation check refuses (`xtask/src/main.rs:645`), and neither does
I/O. `CLAUDE.md`'s crate rules gain a line for each new crate.

## 10. Testing

**English does not move.** Five guards, all in CI:

1. **Identity.** With no language set, `t(s)` returns `s` for every `s`: a property test,
   and a test over every `msgid` of `source.pot`.
2. **The text ledger.** The screenshot suite gains a text mode: `offscreen::render` lays the
   scene out with iced's software renderer, collects every text of the frame (the headless
   harness's operation) and returns without drawing; `assert_matches_golden` compares the
   texts with `fixtures/golden-text/<scene>.txt`, exactly, with no tolerance. It needs no
   GPU, so it runs in `cargo xtask ci` on every machine and both runners
   (`cargo xtask i18n ledger`) *(unverified that every scene lays out under the software
   renderer; a scene that cannot is listed in a skip file with its reason)*. The ledger is
   written once, before any string is touched, and **no file under `fixtures/golden-text/`
   changes during the migration**.
3. **The goldens.** No existing PNG under `fixtures/golden/` changes during the migration.
4. **The existing tests**, unchanged: a migration task adds tests and edits none, apart
   from a `const fn` that a test called in a `const` context.
5. **Formatter equivalence.** Every function converted from a hand-written plural or list
   keeps its unit tests; the `en-US` date path is pinned (§6).

**Everything is translated.**

- **The source ratchet.** `cargo xtask i18n check` counts, per file, text-like literals in
  non-test code that are neither marked (`msg!`, `tf!`) nor listed as not shown
  (`tools/i18n/not-text.toml`: log lines, keys, protocol words). The counts are recorded in
  `tools/i18n/unmigrated.toml` and may only go down; a migration task brings its files to
  zero. At the end the file is empty and the check is absolute.
- **The pseudo-locale.** A built-in language that wraps every translated string in `⟦ ⟧`.
  `cargo xtask i18n coverage` runs the text ledger under it: a text that is a `msgid` of
  `source.pot` and appears unwrapped was marked but displayed without `t`. That list must
  be empty for the scenes of a task's area.
- **Catalogue validity**, at build time and in `i18n check`: every translation parses; its
  arguments and tags are those of its source; plural branches cover the categories the
  language has.

**Other tests**: `resolve_locale` against a table taken from the original's rules; the
language rules of §5.5 as reducer tests; ICU plural and number output for `fr`, `ru`, `ar`,
`ja` on fixed values; the Language page under the headless harness; `flaxative-spell`
against word lists; block 101's `encode(decode(x)) == x` and member-by-member rewrite; the
dictionary store against a local server with a wrong size, a wrong hash, a timeout and a
host outside the allow-list; the squiggle layer's ranges; the context menu's actions.

No test contacts `fluxerstatic.com` or any instance.

## 11. Screenshot scenes

New goldens, drawn in the CI image only:
- `settings_language_full` (+ `light_`): the page with both pickers and the spellcheck
  section; `settings_language_picker_open`; `settings_regional_format_open`;
  `settings_spellcheck_manual` (the grid, one language downloading, one failed, three
  personal words).
- Localized: `fr_chat`, `fr_settings_language`, `de_settings_notifications` (long words),
  `ar_chat` and `ar_settings_language` (right-to-left text, layout as is), `th_settings_language`.
- Spellcheck: `composer_misspelled` (+ `light_`), `composer_context_menu_suggestions`,
  `composer_context_menu_spellcheck`, `edit_box_misspelled`.

Because comparison tolerates 0.5 % of the pixels, each has a behaviour test beside it.

## 12. Parity

Rows updated by the plan's last task:

| File:line | Row | To |
|---|---|---|
| `docs/parity/usersettings.md:68` | Language (19) "Interface language" | done; Partial: `ar`, `he` text only (follow-up issue); CJK and Korean from system fonts |
| `docs/parity/usersettings.md:69` | Language (20) "Regional format" | done |
| `docs/parity/usersettings.md:72` | Language (23) Spellcheck | done; Partial: one engine, no "Spellcheck engine" choice; composer and edit box only |
| `docs/parity/usersettings.md:222, 255` | D25, 17 | done, with this spec and the plan |
| `docs/parity/textchat.md:197` | Settings: Spellcheck | done |
| `docs/parity/settings.toml:873-880, 893-900` | `language-locale`, `language-spellcheck` | done, notes naming the screenshots |

New rows: the composer's context menu (with "Undo", "Redo" and "Show send button" not
built); "Detect while typing"; the personal dictionary; dictionaries downloaded on demand.
The Settings spec §4.2 and the program overview row 17 get this spec's link.

## 13. Deviations from the original (deliberate)

1. The language belongs to the machine, not to the account; the account's `locale` is
   written and followed for the account in view (§5.5).
2. A failed `locale` request does not turn the language back (§5.5).
3. The layout is not mirrored for `ar` and `he` (§7.2).
4. CJK and Korean fonts are the system's (§7.1).
5. One spellcheck engine; the engine choice is not drawn and `engine` is never written (§8.2).
6. `whatlang` instead of `franc-min` for detection; a detected language is downloaded only
   after three detections (§8.2, §8.3).
7. English spellcheck is bundled; the original downloads it (§8.3).
8. The composer's menu has no "Undo", "Redo" or "Show send button" (§8.6).
9. The settings search also matches English labels in another language (§5.6).
10. The client's own strings are translated separately from the original's (§15, D6).

## 14. Risks and what could not be verified

- **`spellbook`**: whether it loads all 39 dictionaries and suggests well. The spell
  engine's first task measures it against a bar, with Hunspell bindings as the fallback
  (§8.2).
- **ICU4X's data size** in the release binary. Measured first; a reduced data set is the
  fallback (§6).
- **The squiggle layer** matching the editor's wrapping. Checked first; a patch to the
  vendored editor is the fallback (§8.5).
- **Right-to-left alignment** of a text widget in iced, and whether any view breaks with
  right-aligned labels (§7.2).
- **The text mode of the screenshot suite**: scenes that need a GPU to lay out (§10).
- **TrueType sizes** of the five script fonts (§7.1).
- **The number of messages the client shares with the original** once every literal, not
  only the constants, is marked: 3,000 to 3,500 is an estimate, and so is the number of the
  client's own strings (1,000 to 1,500). The first `extract` gives the real numbers.
- **`fluxerstatic.com`** is the upstream project's host, not Charles's. It answers today;
  if it stops, downloads fail and system and bundled dictionaries still work. Mirroring the
  39 packages on Charles's instance is a server-side change, outside this repository.
- **The quality of the original's translations** is not judged here. They are used as they
  are, and `own/<locale>.po` can override one.
- **Text stored in state** in the old language after a change (§5.2): expected to be a few
  toasts; the sweep task lists what it finds.

## 15. Decisions (Charles may override any of them)

Each is **[our call]**, with the answer the plan builds on and the alternative.

- **D1 — English text is the key; constants stay `&str`, marked with `msg!`, displayed
  through `t`** (§5.1). Alternative: named ids; rejected for the churn and the mapping.
- **D2 — The active language is process-wide in `flaxative-i18n`**, set only by the app,
  with a thread override for tests (§5.2). Alternative: a handle passed through every view
  and selector.
- **D3 — One language per machine.** The picker also writes the `locale` of the account in
  view; a `locale` change from the server for that account is adopted; a first sign-in on a
  machine that never chose adopts the account's (§5.5). Alternative: the language follows
  the account in view and changes when the view switches accounts.
- **D4 — All 44 locales are listed**, the ten nearly empty ones included, as in the
  original (§5.5). Alternative: list only the 34 translated ones.
- **D5 — Catalogues are vendored as trimmed PO files, compiled by `build.rs`, embedded
  (about 10 MB in the repository, about 3 MB in the binary)** (§5.4). Alternative: download
  per language, which fails offline and before sign-in.
- **D6 — The client's own strings (about 1,000 to 1,500) are translated by agents into the
  33 translated locales**, in `own/<locale>.po`, each file headed "machine translated, not
  reviewed"; until that phase they show in English. Charles reads the French file before it
  ships. Alternative: leave them in English for good; then about a fifth of the interface
  stays English in every language.
- **D7 — ICU4X for plural rules, numbers, dates, lists and sorting**, `en-US` pinned to
  today's code path, 12 MB size bar (§6). Alternative: hand-made tables for 44 locales.
- **D8 — Right-to-left: text only in this sub-project; mirroring is a follow-up issue**
  (§7.2). Alternative: mirror now, about ten more tasks and a second set of goldens.
- **D9 — Bundle the Arabic, Hebrew, Thai, Devanagari and Bengali fonts; CJK and Korean come
  from the system**, with a notice when none is installed (§7.1). Alternative: bundle the
  fork's 90 MB, or download them on demand.
- **D10 — `spellbook` (pure Rust) after a measured go/no-go; one engine; no "Spellcheck
  engine" choice** (§8.2). Alternative: Hunspell through C++ bindings from the start.
- **D11 — Dictionaries: English bundled, the system's on Linux, the rest downloaded from
  `fluxerstatic.com` with the original's checksums** (§8.3). Alternative: mirror them on
  Charles's instance first, or use only system dictionaries on Linux.
- **D12 — Spellcheck reaches the UI through a new sanctioned service, `spell::Speller`**,
  and checks the composer and the inline edit box only (§8.5). Alternative: through the
  store's effects, one event per pause in typing.
- **D13 — `whatlang` for "Detect while typing"** (§8.2). Alternative: no detection in the
  first version; the user picks languages.
- **D14 — The settings search matches translated and English labels and keywords** (§5.6).
- **D15 — Spellcheck does not wait for the string migration.** It needs only the
  `flaxative-i18n` crate and the proto task, and runs beside the migration waves (plan).
- **D16 — The fork's `main` at `92fbde20e` is the reference**, not the older checkout with
  34 locales (Paths).
