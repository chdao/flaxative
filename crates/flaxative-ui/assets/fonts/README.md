# Bundled fonts

"Fluxer Sans" and "Fluxer Mono" are the Fluxer fork's Modified Versions of IBM Plex Sans and
IBM Plex Mono, taken from `packages/fonts/files/FluxerSans` and `FluxerMono` in the fork.
"Fluxer Sans Arabic", "Fluxer Sans Hebrew", "Fluxer Sans Thai Looped" and "Fluxer Sans
Devanagari" are its Modified Versions of the IBM Plex Sans script families, and "Fluxer Sans
Bengali" its Modified Version of Noto Sans Bengali 3.011, taken from
`packages/fonts/files/FluxerSans<Script>` (i18n spec §7.1). `NOTICE.md`,
`LICENSE-IBM-PLEX.txt` and `LICENSE-NOTO-SANS-BENGALI.txt` are copied unchanged from
`packages/fonts/` and apply to the files here (SIL Open Font License 1.1): the Bengali files
under the Noto licence, all the others under the Plex one.

Changes made for this repository, on top of those listed in `NOTICE.md`:

- Container converted from WOFF2 to TrueType with `woff2_decompress` (google/woff2), because
  iced's text stack does not read WOFF2. Glyphs, tables and name records are unchanged.
- Only the weights the web app's CSS uses are bundled: Sans 400/500/600/700 and Mono 400/700,
  each with its italic; the five script families 400/500/600/700, upright only (the fork
  builds no italics of them). The script files take 3.8 MB (the i18n plan's bar is 8 MB).

To refresh: `woff2_decompress <fork>/packages/fonts/files/FluxerSans/FluxerSans-Regular.woff2`
(and so on for each file listed in `src/theme/fonts.rs`, the script ones from
`files/FluxerSansArabic`, `FluxerSansHebrew`, `FluxerSansThaiLooped`, `FluxerSansDevanagari`
and `FluxerSansBengali`), then copy the `.ttf` files here.

## Noto Sans CJK

`NotoSansCJK-Regular.ttc` and `NotoSansCJK-Bold.ttc` are the Noto Sans CJK collections,
version 2.004 (release `Sans2.004` of notofonts/noto-cjk), unmodified: Japanese, Korean and
Simplified and Traditional Chinese are drawn with them when the system has no font for them
(issue #1240). Each holds ten faces: "Noto Sans CJK JP", "KR", "SC", "TC" and "HK" and "Noto
Sans Mono CJK" of the same five regions. `LICENSE-NOTO-SANS-CJK.txt` is the release's
`LICENSE` (SIL Open Font License 1.1), unchanged; it applies to both files.

Copyright 2014-2021 Adobe (http://www.adobe.com/), with Reserved Font Name 'Source' (the
fonts' own copyright record). "Noto" is a trademark of Google Inc.

| File | Source | SHA-256 |
| --- | --- | --- |
| `NotoSansCJK-Regular.ttc` | `NotoSansCJK-Regular.ttc` in https://github.com/notofonts/noto-cjk/releases/download/Sans2.004/03_NotoSansCJK-OTC.zip (zip SHA-256 `528f4e1b25ff3badb0321b38d015d954c4c0de926c7830ef50e4a1948f6a3eed`) | `b76b0433203017ca80401b2ee0dd69350349871c4b19d504c34dbdd80541690a` |
| `NotoSansCJK-Bold.ttc` | the Fluxer fork, `fluxer_api/pkgs/email/src/operator_pass_certificate/fonts/NotoSansCJK-Bold.ttc` at commit `92fbde20e`; byte for byte the `NotoSansCJK-Bold.ttc` of the same release zip | `faa5f3656a78b2e2d450d27fe8382c778bc2b6bb5ea29c986664a6a435056ceb` |
| `LICENSE-NOTO-SANS-CJK.txt` | `LICENSE` in the same release zip | `6a73f9541c2de74158c0e7cf6b0a58ef774f5a780bf191f2d7ec9cc53efe2bf2` |

Only the two weights are bundled (39.5 MB together; about 28.7 MB more in a squashfs
compressed with zstd, as the AppImage is). Medium (500) text uses the Regular faces and
SemiBold (600) text the Bold ones, as a browser's font matching picks the nearest weight:
`src/theme/fonts.rs` registers those faces a second time at the in-between weight. Which
region's face draws a Chinese character (Han) follows the system's locale (`ja` Japanese,
`ko` Korean, `zh-TW` and `zh-Hant` Traditional, `zh-HK` and `zh-MO` Hong Kong, anything else
Simplified Chinese, as cosmic-text's own Linux list does); kana are always drawn with the
Japanese face and Hangul with the Korean one.

To refresh: download `03_NotoSansCJK-OTC.zip` from the latest `Sans*` release of
https://github.com/notofonts/noto-cjk/releases, check it, and copy its
`NotoSansCJK-Regular.ttc`, `NotoSansCJK-Bold.ttc` and `LICENSE` (as
`LICENSE-NOTO-SANS-CJK.txt`) here; update the version and the checksums above.
