# Bundled English dictionary (i18n spec §8.3)

Compiled into the client (`src/dictionary.rs`, `english()`), so spellcheck works on the first
run and offline. The other 38 dictionaries of the original's table are never bundled: the
dictionary store reads them from the system or downloads them on demand.

| | |
| --- | --- |
| Package | `dictionary-en` 4.0.0, by wooorm/dictionaries, <https://github.com/wooorm/dictionaries/tree/main/dictionaries/en> (en_US Hunspell dictionary 2020.12.07, from SCOWL) |
| Archive | <https://registry.npmjs.org/dictionary-en/-/dictionary-en-4.0.0.tgz>, SHA-256 `160cba5e6c0230d43d70b0c929e498566ff2c3c4bcf840318d98ce28e31ee756` |
| Retrieved | 2026-12-07 |
| Files | `package/index.aff` (3,086 bytes, SHA-256 `8ae1f19d4840d957728ad90555d5a8dff6cc5c046279c95ff0c00fc0a0136c7b`) and `package/index.dic` (551,762 bytes, SHA-256 `f0b1a234bd178bdd01875b2a392a9647f888b8fe879f79c52aae62c2759b3647`), the size and hash the original's `SpellcheckDictionaries.ts` pins; unchanged |
| Licence | The package's `license` file, copied unchanged as `LICENSE`: SCOWL's and VarCon's permission notices (Kevin Atkinson, Benjamin Titze), Geoff Kuenning's BSD-style Ispell licence, WordNet's and UKACD's notices, and the public-domain sources. The package declares it `(MIT AND BSD)` |

The test `bundled_english_matches_the_table_hash` fails if either file changes.
