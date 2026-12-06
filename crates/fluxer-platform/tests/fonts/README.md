# Font fixtures for `cosmetic_fonts`

Two small, valid fonts the font validation tests (`tests/cosmetic_fonts.rs`,
`tests/cosmetic_fonts_corpus.rs`, `tests/restricted_loads.rs`) start from. Every malformed font
the tests use is made from these two in the tests (`tests/common/sfnt.rs`), never checked in.

| File | Outlines | Family (name id 16, else 1) | Glyphs |
|---|---|---|---|
| `valid.ttf` | TrueType (`0x00010000`, `glyf` + `loca`) | `Noto Sans` (id 1 only) | 96 |
| `valid.otf` | CFF (`OTTO`, `CFF `) | `Noto Sans CFF` (id 16; id 1 is `Noto Sans CFF Text`) | 96 |

Both have 1000 units to the em, a "W" advance of 930 and an `OS/2.sxHeight` of 536.

**Source.** These are byte-identical copies of the server fork's fixtures
(`charles/fluxer`, branch `feature/member-cosmetics`,
`fluxer_api/src/api/cosmetics/tests/fonts/`), so both validators are tested on the same files.
They are Noto Sans Regular 2.015 (`NotoSans-Regular.ttf`, The Noto Project Authors), licensed
under the SIL Open Font License 1.1 with no Reserved Font Name (`OFL.txt`). Both files are
Modified Versions under the OFL and are distributed under the same licence.

**How they were made** (once, on the server side, with fontTools 4.68; this repo never runs it):

```sh
pyftsubset NotoSans-Regular.ttf --unicodes=U+0020-007E --no-hinting \
  --layout-features='kern' --name-IDs='0,1,2,3,4,5,6,13,14' --output-file=valid.ttf
```

`valid.otf` is `valid.ttf` redrawn into CFF charstrings with `fontTools.pens.t2CharStringPen` and
`fontTools.fontBuilder.FontBuilder` (same glyph order, cmap, advances and vertical metrics,
`OS/2.fsType = 0`), renamed to the family `Noto Sans CFF`, with name id 1 set to a different
string so the tests can tell that id 16 wins.

Basic Latin only: a name with `é` has no glyph in either font.

The devserver's fonts (plan Decision 12, `fixtures/fonts/`, Task 18) are separate files; these
stay with the crate's tests.
