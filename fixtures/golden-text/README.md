# The text ledger

One file per screenshot scene (`<scene>.txt`, as `fixtures/golden/<scene>.png`): the texts the
scene shows, one per line, in layout order (every `text` widget, the visible text of every text
input, its value or its placeholder, then what floats over the screen). A line is the text with
`\` written `\\`, a line feed `\n`, a carriage return `\r`, a tab `\t` and any other control
character `\u{…}`; an empty text is an empty line.

The ledger is the i18n plan's exact guard that English does not move (spec §10, plan Task 4):
the comparison has no tolerance, needs no GPU and runs on every machine.

- `cargo xtask i18n ledger` compares (it runs `flaxative-ui`'s `screenshots` test binary with
  `FLUXER_TEXT_LEDGER=1 -- --ignored`, skipping the tests of `tools/i18n/ledger-skip.toml`).
- With `UPDATE_TEXT_LEDGER=1` as well, the files are written instead. During the migration
  (plan Tasks 11 to 28) no file here changes; a new scene adds its file.
- With `FLAXATIVE_I18N_PSEUDO=1` instead, the suite runs in the pseudo-locale and writes the
  texts to `<target dir>/i18n-pseudo/` (or `FLAXATIVE_I18N_PSEUDO_OUT`) for
  `cargo xtask i18n coverage`; nothing here is read or written.

Without a runner, the same by hand:

```sh
FLUXER_TEXT_LEDGER=1 cargo test -p flaxative-ui --test screenshots -- --ignored --exact \
  --skip <each test of tools/i18n/ledger-skip.toml>
```

A test listed in `tools/i18n/ledger-skip.toml` cannot run in text mode (it reads the frame's
pixels); its scenes have no file here. The in-game overlay's scenes (`overlay/`, drawn by
`tests/overlay_content.rs` with the software renderer) are not in the ledger.
