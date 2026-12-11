# Flag banner assets (#1528)

Compiled into the client (`src/widgets/flag_banner/art.rs`; `build.rs` lists `set/`). Every flag
a banner or the picker draws comes from here, the same on every server and independent of its
emoji set (Charles, 2026-11-29, of the emoji flags: "these flags don't look that good, can we
another source for them?"). The client makes no request to draw a flag.

## Country flags (`set/<CODE>.svgz`): lipis/flag-icons, MIT

| | |
| --- | --- |
| Project | flag-icons by Panayiotis Lipiridis, <https://github.com/lipis/flag-icons> |
| Commit | `4612960fd030e9e37648ec0f0cd19a663e27831e` (`main`, committed 2026-11-25T23:31:05Z) |
| Archive | <https://codeload.github.com/lipis/flag-icons/tar.gz/4612960fd030e9e37648ec0f0cd19a663e27831e>, SHA-256 `0357173bfec40e9210b31d479f89d267959135688f2dfc091e2ef9065ad0a822` |
| Retrieved | 2026-11-29 |
| Files | `flags/4x3/<code>.svg` (4:3) for the 251 codes of `names.tsv` other than the subdivisions: the 249 ISO 3166-1 alpha-2 codes, `eu`, `un` (the set's regional extras such as `es-ct`, `gb-sct`, `arab` and its `xx` placeholder are not taken) |
| Licence | MIT, the repository's `LICENSE` at that commit, copied unchanged as `LICENSE-flag-icons.txt` ("Copyright (c) 2013 Panayiotis Lipiridis") |

Changes: none to any shape or attribute. `tools/flag-icons/import.py` checked each file (plain
vector art only: no script, image, foreignObject, style, text, link, event attribute or external
reference; all 251 passed), removed comments, the XML declaration, `<metadata>` and the
whitespace between tags, checked with `rsvg-convert` that each minified file renders exactly as
the original, and gzip-compressed it (level 9, mtime 0; resvg's parser reads gzip directly, so
a flag is decompressed only when it is first drawn). 1,657,238 bytes of SVG become 555,090
compressed; the largest are Serbia's (49,964 bytes), Mexico's (29,610), Bolivia's (24,798), El
Salvador's (21,663) and Montenegro's (21,447), all coats of arms. To update: download the
set at a new commit into an empty directory, run
`python3 -I tools/flag-icons/import.py <checkout>/flags/4x3 .`, record the commit here, and run
`cargo test -p flaxative-ui flag_banner` (every flag is composed by a test).

Checked against a second renderer on 2026-11-29: every flag drawn by resvg 0.45 at 256 px height
next to `rsvg-convert` (librsvg 2.x). No flag renders wrong; the largest differences are
antialiasing along fine curves (British Indian Ocean Territory's waves, the Cayman Islands' and
other coats of arms: under 5 % of pixels differ by more than 48 of 255, none visibly).
Nepal's flag is its pennant on a transparent 4:3: the banner draws it whole on the row's
background (`compose::Art::shaped`).

## Subdivision flags

Both files are copied **unchanged** (byte for byte) from Wikimedia Commons: they are already
small (under 1 KB), use only paths, fills and `<use>`, and render correctly with resvg 0.45
(compared at 256 px height with `rsvg-convert` 2.x on 2026-11-29: same shapes and colours).

| File | Source | Author (per Commons) | Licence statement on the file page | Retrieved | SHA-1 (Commons) |
| --- | --- | --- | --- | --- | --- |
| `CA-QC.svg` (Quebec, 3:2) | <https://commons.wikimedia.org/wiki/File:Flag_of_Quebec.svg>, original <https://upload.wikimedia.org/wikipedia/commons/5/5f/Flag_of_Quebec.svg> (revision of 2025-09-02T23:06:51Z) | Original design René Chaloult; vector by Krun; source "Government of Quebec" | `{{PD-Canada}}`: public domain in Canada (Crown copyright expired); Commons metadata `LicenseShortName: Public domain`, `AttributionRequired: false` | 2026-11-29 | `a7ac82df064bb3627cb26752b1397446fd39e04f` |
| `US-MD.svg` (Maryland, 3:2) | <https://commons.wikimedia.org/wiki/File:Flag_of_Maryland.svg>, original <https://upload.wikimedia.org/wikipedia/commons/a/a0/Flag_of_Maryland.svg> (revision of 2023-06-02T22:18:19Z) | Michael Wheeler (via openclipart.org/detail/90175; design per sos.maryland.gov/Pages/Services/MdFlag.aspx) | `{{PD-1923}}` (design published before 1923) and `{{PD-OpenClipart}}` (openclipart.org dedicates its clip art to the public domain); `{{insignia}}` (an official insignia: its use may be restricted by law independently of copyright); Commons metadata `LicenseShortName: Public domain`, `AttributionRequired: false` | 2026-11-29 | `f2ae6e7fb45fa135a0a2914baff7f7458bce7f23` |

## The Arab League flag (`arab-league.svg`): public domain

The Language page's mark for Arabic (i18n plan Task 10), as the original draws it
(`fork:fluxer_app/src/features/user/utils/LocaleUtils.ts:203`, `flagImageUrl`): the fork's
`fluxer_app/src/media/images/arab-league-flag.svg` at `92fbde20e`, copied **unchanged** (its first
line is `SPDX-License-Identifier: LicenseRef-PublicDomain`). Plain vector art: no script, image,
style, text or link. `src/screens/settings/language.rs` includes it; no flag banner draws it.

## Country and region names (`names.tsv`)

- The 249 ISO 3166-1 alpha-2 codes and their English names are tzdata's
  `iso3166.tab` (release 2026f, as packaged by Arch Linux), which says of itself: "This file is
  in the public domain, so clarified as of 2009-05-17 by Arthur David Olson." The names are
  tzdata's own usual English names ("Britain (UK)", "Korea (South)"), kept as they are.
- The third column (other names the picker's search also matches, such as "United Kingdom" or
  "Czechia"), `EU` ("European Union"), `UN` ("United Nations"), `CA-QC` ("Quebec", "Québec") and
  `US-MD` ("Maryland") were written for this client on 2026-11-29 (common English names; no
  other source).

To add a subdivision flag: put its SVG here as `<CODE>.svg`, add a row above and to `names.tsv`,
add it to `art::SUBDIVISIONS`, and check its raster (`cargo test -p flaxative-ui flag_banner`).
