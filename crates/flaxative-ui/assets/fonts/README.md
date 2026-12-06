# Bundled fonts

"Fluxer Sans" and "Fluxer Mono" are the Fluxer fork's Modified Versions of IBM Plex Sans and
IBM Plex Mono, taken from `packages/fonts/files/FluxerSans` and `FluxerMono` in the fork.
`NOTICE.md` and `LICENSE-IBM-PLEX.txt` are copied
unchanged from `packages/fonts/` and apply to every file here (SIL Open Font License 1.1).

Changes made for this repository, on top of those listed in `NOTICE.md`:

- Container converted from WOFF2 to TrueType with `woff2_decompress` (google/woff2), because
  iced's text stack does not read WOFF2. Glyphs, tables and name records are unchanged.
- Only the weights the web app's CSS uses are bundled: Sans 400/500/600/700 and Mono 400/700,
  each with its italic.

To refresh: `woff2_decompress <fork>/packages/fonts/files/FluxerSans/FluxerSans-Regular.woff2`
(and so on for each file listed in `src/theme/fonts.rs`), then copy the `.ttf` files here.
