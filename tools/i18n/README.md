# tools/i18n

## What it does

The records of `cargo xtask i18n check`'s source ratchet (sub-project 17, the interface
language; spec `docs/superpowers/specs/2026-12-06-flaxative-i18n-design.md` §10, plan Task 3):

- **`unmigrated.toml`**: per file of `flaxative-core`, `flaxative-ui`, `flaxative-platform` and
  `apps/flaxative`, the number of text-like string literals in non-test code that are neither
  marked (`msg!`, `tf!`) nor listed in `not-text.toml`. Written by
  `cargo xtask i18n check --update`, never by hand. A count only goes down: `check` fails when
  a file has more than its count, when a file not listed has any, and when a file has fewer
  (until `--update` records it). A migration task ends with its files gone from it; at the end
  of the migration (plan, Task 28) the file is empty.
- **`not-text.toml`**: the literals of non-test code that are not shown to the user (a key, a
  protocol word, a font or time-zone name, a diagnostic that stays English), which the ratchet
  does not count. One table per file, keyed by the path from the workspace root; in it each
  literal (its value, escapes resolved) maps to a one-word reason, and `"*"` covers the whole
  file:

  ```toml
  ["crates/flaxative-ui/src/cosmetic_fonts.rs"]
  "*" = "font"

  ["crates/flaxative-platform/src/shortcuts/keys.rs"]
  "Escape" = "key"
  ```

  `check` fails on an entry whose file is gone or whose literal is no longer an unmarked
  literal of that file, and on a reason that is not one word.

**What counts as a text-like literal** (`xtask/src/i18n/scan.rs`): a string literal (raw
strings included; byte and C strings never) with two or more words, at least one of them made
of letters (`"Add a friend"`, `"Bearer {}"`), or one capitalised word (`"Cancel"`, `"Mute."`).
Placeholders (`{…}`) are ignored and URLs are not text, so keys (`"user_id"`), paths, MIME
types, environment variable names and single lower-case words are not counted. **Not looked
at**: comments and doc comments; test code (`#[test]` and `#[cfg(test)]` items, a
`#[cfg(test)] mod x;`'s file, `tests/`, the `testing` and `test_support` modules); the
arguments of logging (`info!`, `warn!` …), printing, assertion and panic macros (`assert!`,
`panic!`, `unreachable!` …), of `.expect(…)` and of attributes; `macro_rules!` bodies.

- **`coverage-allow.toml`**: the lines `cargo xtask i18n coverage` would list that are data equal
  to a message, not interface text shown without `t` (a fixture's role named "Members", a
  language's name in itself, the server's report flow, a widget scene whose labels the test
  writes). One table per scene, or per scene prefix ending in `*`; in it each text maps to a
  one-word reason (`fixture`, `server`, `native`, `tag`).
- **`ledger-skip.toml`**: the screenshot tests the text ledger cannot run (they read pixels).

## How to use it

- Find what to migrate: `cargo xtask i18n check --list crates/flaxative-ui/src/screens/login`
  prints each counted literal of those files with its line.
- After marking strings or listing what is not text: `cargo xtask i18n check --update`, then
  commit `unmigrated.toml` with the change. Both files are registries: on a merge conflict keep
  both sides, then run `--update` again.
- New code: mark the text with `msg!` and display it with `t` (`CLAUDE.md`); a new literal in
  any file fails `check` (`cargo xtask ci` runs it).
- Regenerating the baseline from scratch (main session only): delete `unmigrated.toml` and run
  `cargo xtask i18n check --update`.

## What it depends on

`cargo xtask i18n` (`xtask/src/i18n/`); nothing reads these files at run time.
