# Test fonts of member cosmetics

The two name fonts of the devserver's `cosmetics` scenario (member cosmetics plan, Decision 12),
served at `{media}/cosmetic-fonts/{id}/{asset}.{ttf|otf}`. The font validators' tests (plan
Tasks 7 and 28) make their malformed corpus from these two files in the tests; it is never
checked in.

| File | Outlines | Family (name id 1; no id 16) | Glyphs | Bytes | SHA-256 (first 8 digits: the scenario's `asset`) |
|---|---|---|---|---|---|
| `cosmetics-sans.ttf` | TrueType (`0x00010000`, `glyf` + `loca`) | `Cosmetics Sans` | 96 | 11 168 | `e2239cb5…` |
| `cosmetics-serif.otf` | CFF (`OTTO`, `CFF `) | `Cosmetics Serif` | 96 | 17 040 | `2339a7b0…` |

Both pass the rules of spec §5.3: static (no `fvar`, `gvar`, `STAT`, …), 14 and 12 tables, every
required table, `OS/2.fsType` 0, a family name of under 64 printable characters that is neither
"Fluxer Sans" nor "Fluxer Mono". "W" is about 15 px wide at 16 px and the x-height is 54 % of the
em, so the client finds them usable.

**Basic Latin only** (U+0020–U+007E): a name with `é` has no glyph in either font, which is how
the `cosmetics` scenario shows the fallback.

**Source.** Noto Sans Regular and Noto Serif Regular 2.015 (`NotoSans-Regular.ttf`,
`NotoSerif-Regular.ttf`, The Noto Project Authors, as packaged by Arch Linux's `noto-fonts
1:2026.11.01-1`), licensed under the SIL Open Font License 1.1 with no Reserved Font Name
(`OFL.txt`). Both files are Modified Versions under the OFL, renamed, and distributed under the
same licence.

**How they were made** (once, with fontTools 4.68; the repo never runs this):

1. Each source was subset with fontTools' `Subsetter`, as
   `pyftsubset <source> --unicodes=U+0020-007E --no-hinting --layout-features=kern --name-IDs=0,1,2,3,4,5,6,13,14`
   does, keeping the `.notdef` outline.
2. The names were set to the family `Cosmetics Sans` (`Cosmetics Serif`), style `Regular`, full name
   `Cosmetics Sans Regular`, PostScript name `CosmeticsSans-Regular` (`CosmeticsSerif-Regular`),
   Windows names only; `OS/2.fsType` set to 0.
3. `cosmetics-serif.otf` was then redrawn into CFF charstrings with
   `fontTools.pens.t2CharStringPen.T2CharStringPen` and built with `fontTools.fontBuilder.FontBuilder`
   (same glyph order, cmap, advances, vertical metrics and `GDEF`/`GPOS`/`GSUB`, `OS/2.fsType = 0`).

The server's own test fonts (`fluxer_api/src/api/cosmetics/tests/fonts/` on the fork branch
`feature/member-cosmetics`) are made the same way from Noto Sans.
