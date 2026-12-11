# `spellbook` go/no-go (i18n Task 29, spec §8.2)

Measured on 2026-12-07, before any of `flaxative-spell` was written, with `spellbook` 0.4.2 on
the original's 39 dictionaries. Verdict: **go**, with one measure the crate takes (malformed
`.dic` lines are dropped, below); Turkish does not load and Estonian over-accepts.

## Method

- **Files.** The 39 `dictionary-<x>` packages at the versions of the original's
  `SpellcheckDictionaries.ts` (`fork:fluxer_desktop/src/main/SpellcheckDictionaries.ts`), as
  npm tarballs from the public registry, fetched by hand into a directory outside the
  repository. Every `index.aff` and `index.dic` matched the table's size and SHA-256 before it
  was used. Only `dictionary-en` is committed (`crates/flaxative-spell/assets/en/`).
- **Word list**, per dictionary: 1,000 stems taken at even intervals from its `.dic` (flags
  and morphology stripped; letters only, two or more), plus a misspelling of each stem of four
  letters or more (its two middle letters swapped, kept when it is not itself a stem): 1,504
  to 1,992 words. The reference verdict for every word is Hunspell 1.7.6's (`hunspell -l`
  with the same files). **Pass** = `spellbook` agrees with Hunspell on at least 99 % of the
  list.
- **Load**: `spellbook::Dictionary::new` on the two files already in memory; **memory**: the
  growth of resident memory across it (`/proc/self/statm`), one process per dictionary.
  **10,000 checks**: the word list, cycled. **50 suggestions**: the first 50 misspellings of
  the list; total and slowest single call.
- **English suggestions**: 50 common typos with their intended word (`recieve` → `receive`,
  `teh` → `the`, `definately` → `definitely`, `alot` → `a lot`, …); a hit is the intended word
  among the first six suggestions.
- Release build (`opt-level = 3`), one thread, AMD Ryzen 9 9950X, Linux.

## Bar (spec §8.2) and result

| Bar | Result |
| --- | --- |
| 36 of 39 load and pass their word list | **37 of 39** with the crate's lenient parse (35 of 39 with `spellbook` alone) |
| English loads in under 300 ms | **4 ms** (2.2 MB) |
| 40 of 50 English typos have the intended word in the first six | **50 of 50** |

- **Danish and Galician** fail to parse as published: `spellbook` refuses a `.dic` line whose
  flags are not numbers under `FLAG num` (Danish: three lines such as `"A/S"`; Galician: one
  corrupted line), which Hunspell tolerates. `Dictionary::parse` therefore drops a `.dic`
  line `spellbook` reports as malformed and parses again, at most `MAX_DROPPED_LINES` (32)
  times. Danish then loads (3 lines dropped) and agrees on 99.69 %, Galician (1 line) on 100 %.
  The rows below for these two are with that measure.
- **Turkish** does not load: its `.aff` uses flag `0` (`SFX 0 …`) under `FLAG num`, which
  `spellbook` refuses ("flag cannot be zero") and Hunspell accepts. Turkish is not checked:
  `Dictionary::parse` returns an error, which the store treats as a failed dictionary (Task 32).
  A fix belongs upstream in `spellbook`.
- **Estonian** loads but accepts 114 of 943 misspellings that Hunspell rejects (compounds), so
  it fails the 99 % bar: its squiggles will miss some words. All its correct words are accepted.
- Norwegian (5 misspellings accepted as compounds) and Korean (1) pass.
- Esperanto gives no suggestion for 22 of its 50 misspellings; every other dictionary gives
  some for all 50.
- Suggesting is the slow part: tens of milliseconds per word in most languages, up to 1.1 s
  for one Catalan word and 0.9 s for one Danish word. Checking and suggesting run off the UI
  thread (spec §8.5, D12).

## Per dictionary

| Package | Load (ms) | Memory (MB) | Agreement with Hunspell (words differing) | 10,000 checks (ms) | 50 suggestions (ms) | Slowest suggestion (ms) |
| --- | --- | --- | --- | --- | --- | --- |
| `dictionary-be` | 16 | 6.2 | 100.00% (0) | 9.8 | 1438 | 47 |
| `dictionary-bg` | 11 | 6.3 | 100.00% (0) | 4.5 | 1554 | 125 |
| `dictionary-ca` | 25 | 9.4 | 100.00% (0) | 27.8 | 7081 | 1122 |
| `dictionary-cs` | 36 | 18.0 | 100.00% (0) | 44.4 | 4212 | 140 |
| `dictionary-da` (3 lines dropped) | 50 | 17.2 | 99.69% (6) | 172.4 | 11936 | 893 |
| `dictionary-de` | 9 | 4.6 | 100.00% (0) | 42.2 | 1381 | 93 |
| `dictionary-el` | 135 | 60.2 | 100.00% (0) | 2.5 | 13846 | 423 |
| `dictionary-en` | 4 | 2.2 | 100.00% (0) | 1.4 | 390 | 13 |
| `dictionary-en-gb` | 5 | 2.3 | 100.00% (0) | 1.6 | 380 | 15 |
| `dictionary-eo` | 3 | 2.3 | 100.00% (0) | 15.6 | 310 | 13 |
| `dictionary-es` | 9 | 5.5 | 100.00% (0) | 12.5 | 832 | 49 |
| `dictionary-et` | 43 | 20.6 | 94.13% (114) | 17.3 | 3929 | 145 |
| `dictionary-eu` | 48 | 22.7 | 100.00% (0) | 264.1 | 4095 | 272 |
| `dictionary-fa` | 13 | 7.2 | 100.00% (0) | 3.0 | 1060 | 36 |
| `dictionary-fo` | 17 | 10.1 | 100.00% (0) | 22.8 | 1636 | 66 |
| `dictionary-fr` | 10 | 5.6 | 100.00% (0) | 38.2 | 8026 | 490 |
| `dictionary-gl` (1 line dropped) | 69 | 21.9 | 100.00% (0) | 64.1 | 3038 | 389 |
| `dictionary-he` | 60 | 20.3 | 100.00% (0) | 0.9 | 5520 | 195 |
| `dictionary-hr` | 6 | 2.8 | 100.00% (0) | 10.0 | 696 | 24 |
| `dictionary-hu` | 38 | 12.7 | 100.00% (0) | 88.9 | 1928 | 66 |
| `dictionary-is` | 24 | 11.4 | 100.00% (0) | 60.8 | 3609 | 151 |
| `dictionary-it` | 10 | 5.0 | 100.00% (0) | 9.4 | 1510 | 78 |
| `dictionary-ko` | 68 | 32.7 | 99.95% (1) | 6.9 | 1648 | 44 |
| `dictionary-lt` | 11 | 5.0 | 100.00% (0) | 11.7 | 1147 | 44 |
| `dictionary-lv` | 11 | 5.8 | 100.00% (0) | 20.9 | 1293 | 54 |
| `dictionary-nb` | 47 | 19.9 | 99.74% (5) | 16.5 | 5799 | 287 |
| `dictionary-nl` | 19 | 9.3 | 100.00% (0) | 19.9 | 1304 | 87 |
| `dictionary-pl` | 54 | 19.8 | 100.00% (0) | 64.5 | 4644 | 161 |
| `dictionary-pt` | 49 | 22.8 | 100.00% (0) | 42.8 | 988 | 45 |
| `dictionary-pt-pt` | 5 | 2.5 | 100.00% (0) | 3.7 | 509 | 20 |
| `dictionary-ro` | 20 | 9.0 | 100.00% (0) | 7.8 | 1756 | 74 |
| `dictionary-ru` | 28 | 12.9 | 100.00% (0) | 7.4 | 2492 | 110 |
| `dictionary-sk` | 35 | 18.9 | 100.00% (0) | 24.7 | 3287 | 101 |
| `dictionary-sl` | 35 | 17.4 | 100.00% (0) | 4.7 | 3274 | 125 |
| `dictionary-sr` | 40 | 21.5 | 100.00% (0) | 1.0 | 4234 | 135 |
| `dictionary-sv` | 24 | 8.9 | 100.00% (0) | 72.5 | 2901 | 197 |
| `dictionary-tr` | does not load: failed to parse .aff file on line 6: flag is malformed: flag cannot be zero | | | | | |
| `dictionary-uk` | 90 | 27.9 | 100.00% (0) | 23.4 | 7772 | 244 |
| `dictionary-vi` | 0 | 0.5 | 100.00% (0) | 0.4 | 31 | 3 |
