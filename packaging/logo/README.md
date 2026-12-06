# Flaxative logo

Charles's toilet-roll sketch (2026-11-13) redrawn in the Fluxer palette: a white roll with a
deep-indigo (`#1d1a6b`) outline on the brand indigo (`#4641d9`, `--brand-primary`), its sheet
printed with the original Fluxer mark's two waves. Round, like the original Fluxer icon: the
indigo is a disc and the drawing is scaled to 80 % around its centre to fit inside it.
Flaxative: flax (seed), laxative, Fluxer.

- `flaxative.svg`: the logo, for 32 px and up. Source of `packaging/linux/flaxative.svg` (a
  copy).
- `flaxative-small.svg`: the 16 and 24 px variant, without the waves and with a heavier outline.
- `tray/`: the monochrome tray glyph (#1538), the roll alone in one colour on a transparent
  background (the client paints it white or near-black by its alpha and crops it to the
  drawing; `flaxative_platform::tray::icon`). `mono-mark.svg` is the one in use: the solid roll
  with its core, the edge of its end and the waves cut out; `mono-mark-small.svg` is the same
  without the waves and with a wider core, below 22 px. `mono-outline.svg` (line art) and
  `mono-ring.svg` (the disc as a ring around the roll) are candidates drawn only by
  `cargo run -p flaxative-platform --example tray_icons -- <dir>`.

`packaging/windows/flaxative.ico` holds 16, 24 (small variant) and 32, 48, 64, 128, 256 px.
Rebuild it with:

```text
for s in 16 24; do rsvg-convert -w $s -h $s flaxative-small.svg -o $s.png; done
for s in 32 48 64 128 256; do rsvg-convert -w $s -h $s flaxative.svg -o $s.png; done
magick 16.png 24.png 32.png 48.png 64.png 128.png 256.png ../windows/flaxative.ico
```

`packaging/linux/icons/hicolor/<n>x<n>/apps/flaxative.png` are the same sizes for Linux (16 and
24 from the small variant, 32 to 512 from the logo; #1501). The client installs them besides the
SVG under `~/.local/share/icons/hicolor` (`flaxative_platform::desktop_entry`, embedded with
`include_bytes!`), and `xtask package` puts them in the AppImage under `usr/share/icons/hicolor`
with `.DirIcon` linking to the 256 px one; both name them after the variant's app id
(`flaxative`, `flaxative-preview`). librsvg writes no timestamp, so the same `rsvg-convert` gives
the same bytes. Rebuild them, from this folder, with:

```text
for s in 16 24 32 48 64 128 256 512; do
  src=flaxative.svg; [ $s -le 24 ] && src=flaxative-small.svg
  d=../linux/icons/hicolor/${s}x${s}/apps; mkdir -p $d
  rsvg-convert -w $s -h $s $src -o $d/flaxative.png
done
```

Committed with librsvg 2.63.4. After a change to the logo, rebuild both the `.ico` and the PNGs.
