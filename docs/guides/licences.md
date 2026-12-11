# Licences

Flaxative is under the GNU Affero General Public License, version 3 or later ([`LICENSE`](../../LICENSE)). This page lists the third-party components the packages ship and their licences. Back to the [README](../../README.md).


Flaxative is free software under the GNU Affero General Public License, version 3 or later
(`LICENSE`). It is formerly known as Fluxer Native, a name some paths and crates still carry.

Flaxative links the fork's Markdown parser (`fluxer_markdown_parser`, the same code the server
and the web app run), which is under the GNU AGPL version 3 or later like the rest of Fluxer;
that makes the client binary AGPL-3.0-or-later (`deny.toml`). Besides that, the packages ship
third-party libraries under their own licences:

- **FFmpeg** (https://ffmpeg.org), under the GNU LGPL version 2.1 or later, built without
  any GPL, nonfree or version 3 component (`tools/ffmpeg/configure-flags.txt`; the build
  refuses a configuration that enables one, and `cargo xtask ffmpeg fetch` refuses an archive
  whose `avutil_license()` is not LGPL v2.1+). The libraries are separate files a user may
  replace: `usr/lib/flaxative/` in the AppImage, the DLLs next to `flaxative.exe` on Windows.
  The licence text and a notice with the exact version, the configure line and the URL and
  SHA-256 of the source tarball (kept on the Forgejo release next to the built archives) are
  in `usr/share/doc/flaxative/licenses/ffmpeg/` (Windows: `licenses\ffmpeg\` in the install
  folder); the sources of both are `packaging/licenses/`.
- **dav1d** (AV1 decoding, linked into libavcodec), under its BSD 2-clause licence, in
  `licenses/dav1d/` next to FFmpeg's.
- The bundled assets (fonts, icons, flags, syntax definitions, default avatars, sounds, the
  English spellcheck dictionary) ship with their licence and provenance notices in the same
  licences folder.
- **Noto Sans CJK** 2.004 (notofonts/noto-cjk, release `Sans2.004`; © Adobe, with Reserved
  Font Name "Source"), the Regular and Bold collections unmodified, compiled into the client so
  Japanese, Korean and Chinese are drawn without a system font: SIL Open Font License 1.1, in
  `assets/flaxative-ui/fonts/LICENSE-NOTO-SANS-CJK.txt`, sources and checksums in the
  `README.md` beside it (`crates/flaxative-ui/assets/fonts/`).
- **`dictionary-en`** 4.0.0 (wooorm/dictionaries; the en_US Hunspell dictionary from SCOWL),
  compiled into the client for spellcheck: SCOWL's and VarCon's permission notices, the Ispell
  BSD-style licence and WordNet's and UKACD's notices, in `assets/flaxative-spell/en/LICENSE`
  (`crates/flaxative-spell/assets/en/`). The other languages' dictionaries are not shipped:
  they come from the system or are downloaded on demand under their own licences.
- **eSpeak NG** (https://github.com/espeak-ng/espeak-ng, read aloud's phonemes and the Linux
  system voice), under the GNU GPL version 3 or later: `libespeak-ng.so.1` /
  `libespeak-ng.dll` and its data (`usr/share/flaxative/espeak-ng-data/`, Windows
  `espeak-ng-data\`), cross-built from source on Linux (`tools/espeak-ng`); the source tarball
  is attached to the Forgejo release next to the archives. Linking it makes the program as a
  whole GPL-3.0-or-later, compatible with the AGPL-3.0-or-later the rest is under. Notice and
  licence in `licenses/espeak-ng/`.
- **ONNX Runtime** (https://onnxruntime.ai, the natural voice's inference), Microsoft's CPU
  build under the MIT licence, mirrored unchanged (`tools/onnxruntime`): `libonnxruntime.so.1` /
  `onnxruntime.dll`, loaded only when the natural voice first speaks; `licenses/onnxruntime/`.
- **Microsoft Visual C++ runtime** (Windows only): `msvcp140.dll`, `msvcp140_1.dll`,
  `vcruntime140.dll` and `vcruntime140_1.dll`, which `onnxruntime.dll` needs, shipped
  unchanged next to `flaxative.exe` from Microsoft's Visual C++ 2015–2022 Redistributable
  (app-local redistribution; version and checksums in `tools/onnxruntime/onnxruntime.lock`);
  Microsoft's licence terms in `licenses\vc-runtime\LICENSE.txt`.
- **Kokoro-82M** (the natural voice's model and voices, `onnx-community/Kokoro-82M-v1.0-ONNX`),
  under Apache-2.0, downloaded at run time from Hugging Face on first use, not shipped. The
  text pipeline follows kokoro-js (Apache-2.0); `licenses/kokoro/NOTICE.txt`.
- **MediaPipe Selfie Segmentation** (camera backgrounds' person mask; Google's model as
  `onnx-community/mediapipe_selfie_segmentation` converted it), under Apache-2.0: the
  462,352-byte model is compiled into the client unmodified, copied from the Fluxer fork's
  web client (`crates/flaxative-camera-fx/assets/`, never downloaded);
  `licenses/mediapipe-selfie-segmentation/NOTICE.txt`.

**Mesa** (MIT; `mesa-dist-win`) is used by the Windows CI job only, to draw the renderer
tests in software. It is not part of any package.
