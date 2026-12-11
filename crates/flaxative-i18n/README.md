# flaxative-i18n

## What it does

The interface language (sub-project 17, spec
`docs/superpowers/specs/2026-12-06-flaxative-i18n-design.md` §5), with no I/O:

- **Messages.** The English source text is a message's identity, as in the original's Lingui
  catalogues. `msg!("…")` and `msg!(ctx: "…", "…")` mark a literal for `cargo xtask i18n
  extract` and expand to the literal itself, so a constant keeps its type and its English
  value. `t(source)` and `tc(context, source)` give the text in the current language; in
  English they return `source` itself, the same pointer. `lookup(context, source)` does the
  same for a source that is not `'static`, and is `None` when there is no translation.
- **Messages with arguments** (spec §5.3). A small ICU MessageFormat, as much as the
  original's catalogue uses: named and positional (`{0}`) arguments, `{n, number}`,
  `plural` (`=N`, `zero one two few many other`, `#` for the number), `select`, apostrophe
  quoting as ICU's default mode, and numbered tags (`<0>…</0>`, `<0/>`) for a link or an
  emphasis. `tf!(MESSAGE, name = value, …)` (and `tf!(ctx: "…", MESSAGE, …)`) gives a
  `String`; `format`/`format_ctx` take the arguments as a slice of `(name, Arg)`; `t_rich`
  keeps the tags as `Part::Tag(n, parts)` for the caller to draw. Plural categories come from
  ICU4X (`icu_plurals`) by the interface language; a plural without a branch for a category
  takes `other`, as in the original. `#` and `{n, number}` go through the number formatter,
  plain digits until `flaxative-core` installs ICU's with `set_number_formatter` (i18n Task
  7); a plain `{n}` is written as is. A text argument is wrapped in bidi isolates
  (U+2068 … U+2069, its own bidi controls removed, as the original's `isolateBidi`) when the
  language or the text is right to left. A message is parsed once per (source, translation)
  and kept.
- **A translation never breaks the client.** `validate(source, translation, locale)`: the
  translation parses and has exactly the source's arguments and tags. `build.rs` leaves out
  a translation that fails (with a build warning naming it), `cargo xtask i18n check`
  reports it, and at run time one that fails shows the English source. A source that does
  not parse is shown as written.
- **Locales.** `LOCALES`: the original's 44 locales in its order (code, English name as a
  message, native name, flag), from `LocaleUtils.ts:190-236` of the fork at `92fbde20e`.
  `resolve_locale` is the original's `resolveLocale` (`I18n.ts:104-146`: `fr-CA` → `fr`,
  `zh-Hant-HK` → `zh-TW`, `pt-AO` → `pt-PT`, `nb` → `no`, `tl` → `fil`); `normalize_locale`
  falls back to `en-US` (`SOURCE`). `direction_of` is right to left for `ar`, `he`, `fa`, `ur`.
- **Catalogues.** `locales/upstream/<code>.po` holds the original's translations of the
  messages this client uses (written by `cargo xtask i18n sync`), `locales/own/<code>.po` the
  client's own and corrections (never touched by `sync`); `locales/source.pot` lists the
  messages (written by `cargo xtask i18n extract`). `build.rs` reads `own` before `upstream`
  (the first non-empty translation wins), fails the build on a PO syntax error, and embeds one
  zstd table per locale. A locale's table is decompressed on its first lookup and kept for the
  life of the process. `po` (the PO reader, the layering and the table) is public for the
  xtask commands. As synced (fork `d44075ebb`, i18n Task 28): 3,133 of 4,038 messages are the
  original's, in 42 locales (`tok` has 22); the 905 others are the client's own, machine
  translated into the 33 locales of plan Decision 9 (Tasks 35–38, each file headed "not
  reviewed by a native speaker"). `sync` leaves out an original's translation that does not
  validate (seven: Catalan and Hebrew apostrophe quoting), so it shows in English.
- **The active language.** One per process: `set_language(code)`, called **only by
  `apps/flaxative`** (at start and when the machine's language changes). `language()` and
  `direction()` read it. A thread-scoped override takes precedence, for tests:
  `with_language(code, f)` and `with_catalogue(code, &CATALOGUE, f)` (a catalogue built from a
  test's own PO file), restored when `f` returns or panics. A test never sets the process
  value, so a thread that sets nothing reads English.
- **The pseudo-locale** (feature `pseudo`, enabled by test builds only): `PSEUDO`
  (`x-pseudo`) wraps every text that passes through `t`, `tc` or `lookup` in `⟦ ⟧`, so a text
  shown without them stands out (`cargo xtask i18n coverage`).

## How to use it

```text
use flaxative_i18n::{msg, t, tc};

pub const TIME_FORMAT: &str = msg!("Time format");          // a constant holds source text
pub const DELETE_KEY: &str = msg!(ctx: "keyboard-key-name", "Delete");

text(t(TIME_FORMAT))                                         // whoever displays it translates
text(tc("keyboard-key-name", DELETE_KEY))

fn label(self) -> &'static str { t(msg!("Your account")) }  // a function returning display text
                                                             // translates it itself

const FOUND: &str = msg!("Found {resultCount, plural, one {# result} other {# results}}");
tf!(FOUND, resultCount = results)                            // -> String, in the language
tf!("Page {0} of {1}", 0 = page, 1 = pages)                  // positional arguments
t_rich(msg!("Read the <0>rules</0>."), &[])                  // -> [Text("Read the "), Tag(0, [Text("rules")]), Text(".")]

// Tests:
flaxative_i18n::with_language("fr", || { /* this thread reads French */ });
```

Never translate a value that is compared, stored, logged or sent, and never store translated
text in settings or drafts.

## What it depends on

`zstd` (also at build time, to compress the tables); `icu_plurals` with its compiled data,
and `icu_locale_core` and `fixed_decimal`, the locale and decimal types it reads (both
already its own dependencies). No I/O at run time: the catalogues and the plural rules are
embedded; only `build.rs` reads files. `tests/data/fr.po` holds entries
copied unchanged from the original's French catalogue
(`fluxer_app/src/features/i18n/locales/fr/messages.po` of the fork at commit `92fbde20e`,
AGPL-3.0-or-later); `tests/data/messages/*.po` likewise from the `fr`, `ru`, `ar`, `ja` and `he`
catalogues, and `fixtures/i18n/plural_msgids.txt` lists the 186 `plural` messages of its
`en-US` catalogue.
