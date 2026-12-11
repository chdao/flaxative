# flaxative-spell

## What it does

The spellcheck engine (sub-project 17, spec
`docs/superpowers/specs/2026-12-06-flaxative-i18n-design.md` §8.2, §8.3), with no I/O:

- **`Dictionary`**: one Hunspell `.aff`/`.dic` pair, parsed by `spellbook` (a pure-Rust port of
  Nuspell). `Dictionary::parse` never panics on a malformed file: it returns a `ParseError`.
  A `.dic` line `spellbook` refuses is dropped and the parse retried, at most
  `MAX_DROPPED_LINES` times (the original's Danish and Galician dictionaries need it;
  `tools/spell/measure.md`). Cloning shares the parsed data. Parsing takes from a few to
  about 150 milliseconds and suggesting up to a second: never on the UI thread.
- **`english()`**: the bundled `dictionary-en` 4.0.0 (en-US, `assets/en/`), parsed on first
  use. `BUNDLED_AFF`/`BUNDLED_DIC` are its files.
- **`Checker`**: the dictionaries of the languages being checked plus the personal
  dictionary. A word is correct when any dictionary accepts it, or it is a personal word or
  one of `BUILT_IN_WORDS` (the original's "Fluxer", "fluxer", "Hampus", and "Flaxative",
  "flaxative"), also capitalised or in capitals. `misspelled(text)` gives byte ranges;
  `suggest(word)` gathers each dictionary's suggestions in order, without duplicates, at most
  `MAX_SUGGESTIONS` (12), as the original. Without a dictionary nothing is misspelled.
- **`words(text)`**: what counts as a word (spec §8.5). Skipped: code spans and fences, URLs,
  `@name`, `#channel`, `<@id>` and the other `<…>` references, `:shortcodes:` and custom
  emoji, words with a digit or `_`, and scripts written without spaces (Chinese, Japanese,
  Thai…). Letters, combining marks, and an apostrophe or ZWNJ between letters make a word;
  hyphens and periods split. Byte ranges on character boundaries, in order.
- **`detect(text, among)`**: "Detect while typing" with `whatlang`, among the languages of
  `among` that have a dictionary, over the words of the first 2,000 characters, with at least
  3 letters (D13). `detect_preferring(text, among, preferred)` picks the tag as the original's
  `chooseBundledTagForLanguage`: English is `en-GB` when a preferred language is British,
  else `en-US`. `whatlang` cannot detect Basque, Faroese, Galician or Icelandic: they are
  checked when selected, never detected.
- **The table**: `PACKAGES`, the original's 39 `dictionary-*` packages (version, size and
  SHA-256 of both files), and `LANGUAGES`, its 43 tags with their English and native names
  (`SpellcheckDictionaries.ts`). `language_for`/`package_for` resolve a tag as the original's
  `resolveBundledFor` (`en-US` → `dictionary-en`, `no` → `dictionary-nb`, `de-AT` → `de`).

## How to use it

```text
use flaxative_spell::{Checker, Dictionary, english, package_for};

// Off the UI thread: the store has read and verified the files of `package_for("fr")`.
let french = Dictionary::parse(&aff, &dic)?;
let checker = Checker::new(vec![english().clone(), french], &personal_words);
let squiggles = checker.misspelled(&draft);   // byte ranges into `draft`
let fixes = checker.suggest("recieve");      // ["receive", …]
```

## What it depends on

`spellbook` (MPL-2.0) and `whatlang` (MIT), nothing else. The bundled dictionary's licence is
`assets/en/LICENSE` (SCOWL and Ispell notices; `assets/en/README.md` gives its provenance); the
package ships it with the other assets' notices. Tests: `tests/engine.rs`, `tests/words.rs`,
`tests/detect.rs`; they read no file and download nothing.
