# eSpeak NG (read aloud)

The GPL-3.0-or-later eSpeak NG Flaxative ships: Kokoro's phonemes (`flaxative-speech`) and the
Linux system voice. Spec: `docs/superpowers/specs/2026-12-04-fluxer-native-read-aloud-design.md`
§8; the pin's reasons: `docs/superpowers/research/2026-12-04-read-aloud-spike.md` §4.

- `espeak-ng.lock`: the pin (eSpeak NG master `890071ff30`, whose data is byte-identical to
  the fork's `phonemizer` 1.2.1), its source tarball and the prebuilt archives' SHA-256s.
- `build.sh <linux|windows> <out-dir>`: builds an archive in Ubuntu 22.04 (`ubuntu:22.04`
  image; build-essential autoconf automake libtool pkg-config curl, and mingw-w64 and llvm for
  Windows). Linux: shared `libespeak-ng.so.1` (glibc ≤ 2.35). Windows: `libespeak-ng.dll`
  cross-built with mingw-w64 (no MinGW runtime DLL) plus the MSVC import library
  `espeak-ng.lib`. Both carry all of eSpeak NG's compiled data (18 MB; revision 1 kept only Fluxer's 34
  languages, which crashed eSpeak NG on text in a script whose dictionary was missing) and
  `buildinfo.txt`.
- `.forgejo/workflows/espeak-ng.yaml` runs `build.sh` for both targets and attaches the
  archives and the source tarball to the release `espeak-ng-<version>-r<revision>`; commit
  the printed `[artifacts.*]` lines here. Revisions 1 and 2 were built with `build.sh` in
  `ubuntu:22.04` on a developer machine and uploaded by hand (2026-12-04).
- `cargo xtask espeak-ng fetch|env|build`: fetch and verify the archive into
  `<target dir>/espeak-ng/<version>-r<revision>/<target>/`, print `FLUXER_ESPEAK_NG_DIR` and
  the library search path, or run `build.sh`. `cargo xtask ci` fetches it with FFmpeg.
- Packaging: the AppImage ships `usr/lib/flaxative/libespeak-ng.so.1` and
  `usr/share/flaxative/espeak-ng-data/`; Windows `libespeak-ng.dll` and `espeak-ng-data\`
  next to `flaxative.exe`; both carry `licenses/espeak-ng/{COPYING,NOTICE.txt}`.
