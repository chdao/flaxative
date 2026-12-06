# tools/ffmpeg

The LGPL build of FFmpeg that Flaxative ships for video playback (Text chat plan, Task 63;
Task 64's `flaxative-media-playback` links it through `rsmpeg`).

## What is here

- `ffmpeg.lock`: the one place the versions live. FFmpeg 8.0.x (the line `rsmpeg` 0.18 binds;
  rsmpeg 0.18.0+ffmpeg.8.0 is the newest rsmpeg, so 8.0 rather than 7.1), dav1d (AV1 decoding,
  BSD 2-clause) and nv-codec-headers (NVDEC, MIT, headers only), each with its upstream URL
  and SHA-256; `revision`, bumped whenever the flags or the recipe change the output; and
  `[artifacts.linux-x86_64]` / `[artifacts.win-x64]`, the URL and SHA-256 of the built
  archives on the Forgejo release `ffmpeg-<version>-r<revision>`, which also holds the three
  source tarballs (the LGPL's source offer: `packaging/licenses/ffmpeg/NOTICE.txt` points
  there).
- `configure-flags.txt`: `[common]`, `[linux]` and `[windows]` flags, one per line. Starts
  from `--disable-everything --disable-autodetect`, enables only the playback pieces
  (demuxers mov/matroska/ogg/mp3/aac/flac/wav, the video and audio decoders, dav1d, the
  `atempo`/`aresample` filter chain, the bitstream filters, the MPEG-4 + AAC encoders and the
  MP4 muxer for Task 64's test clips), hardware decoding (VAAPI and NVDEC on Linux, D3D11VA
  and NVDEC on Windows), and no protocol: all I/O goes through a custom `AVIOContext`.
- `build.sh <linux|windows> <out-dir>`: downloads and verifies the sources, builds dav1d
  static and PIC (folded into libavcodec: no extra file), installs nv-codec-headers, configures
  FFmpeg with the flags, **refuses a `config.h` with `CONFIG_GPL`, `CONFIG_NONFREE` or
  `CONFIG_VERSION3`**, builds, sets `RUNPATH=$ORIGIN` on each Linux library (patchelf), writes
  MSVC import libraries (`avcodec.lib`, …) from the `.def` files on Windows (llvm-dlltool),
  writes `buildinfo.toml` (version, revision, the configure line, `license` =
  `avutil_license()` of the build, the source checksums) and packs
  `ffmpeg-<version>-r<revision>-<artifact>.tar.gz`: `include/`, `lib/` (`.so*` with soname
  links, or `.lib`), `bin/` (Windows DLLs), `lib/pkgconfig/` (relocatable through
  `${pcfiledir}`), `buildinfo.toml`. It prints the `[artifacts.*]` lines for the lock.

- `bindings/<version>-r<revision>-win-x64.rs` and `gen-binding.sh`: the Rust bindings of the
  Windows archive's headers, generated on Linux (the Windows runners have no libclang for
  `rusty_ffmpeg`'s bindgen). `cargo xtask ffmpeg fetch --target windows` installs the file as
  the archive's `binding.rs`, so `env` sets `FFMPEG_BINDING_PATH` to it. `gen-binding.sh`
  needs clang, the mingw-w64 headers and the Rust target `x86_64-pc-windows-msvc`; it parses
  for the MSVC ABI (32-bit `long`, `int` enums, `char *` `va_list`) and type-checks
  `rusty_ffmpeg` for that target. Linux generates its bindings at build time.
- `make-fixtures.sh [out-dir]`: the exact commands that made the three test clips of
  `crates/flaxative-media-playback/tests/fixtures/` (H.264 + AAC, VP9 + Opus, AV1; 64×64, one
  second, ≤ 20 KB each). Run with any ffmpeg that has libx264, libvpx-vp9, libopus and
  libaom: the clips are data, nothing GPL is linked or shipped.

## How to use it

Nobody needs to build FFmpeg to build Flaxative: `cargo xtask ffmpeg fetch` downloads the
archive for the host into `<target dir>/ffmpeg/<version>-r<revision>/<artifact>/`, refuses a
SHA-256 mismatch and a `buildinfo.toml` that is not `LGPL version 2.1 or later`;
`cargo xtask ffmpeg env` prints the variables (`FLUXER_FFMPEG_DIR`, `FFMPEG_PKG_CONFIG_PATH`
on Linux, `FFMPEG_INCLUDE_DIR` and `FFMPEG_DLL_PATH` on Windows, `LD_LIBRARY_PATH`/`PATH`, and
`FFMPEG_BINDING_PATH` on Windows, see `bindings/` above). `cargo xtask ci` and
`cargo xtask package` fetch and apply them themselves.

To change the build (new point release, other flags):

1. Edit `configure-flags.txt` or the versions and source checksums in `ffmpeg.lock`, and bump
   `revision`.
2. Build: dispatch `.forgejo/workflows/ffmpeg.yaml` on the branch, which builds both targets
   in Ubuntu 22.04 (the AppImage's glibc baseline), uploads the archives and the sources to
   the release `ffmpeg-<version>-r<revision>` and prints the `[artifacts.*]` lines; or run
   `cargo xtask ffmpeg build [--target windows]` (or `build.sh`) in an Ubuntu 22.04
   container with `build-essential nasm meson ninja-build pkg-config curl ca-certificates
   xz-utils libva-dev patchelf mingw-w64 llvm`, `JOBS=4`, and upload by hand.
3. Commit the printed `[artifacts.*]` lines in `ffmpeg.lock`, then run `gen-binding.sh` and
   commit the new `bindings/` file (delete the old one); xtask's
   `committed_windows_binding_matches_the_lock` test fails until then. If the major library versions
   changed, update `LINUX_BUNDLED` and `WINDOWS_BUNDLED` in `xtask/src/package/libs.rs`.

Recorded choices (revision 1): dav1d is static (FFmpeg links it without trouble); Windows
uses FFmpeg's Win32 threads (`--enable-w32threads`) rather than static winpthreads, so the
DLLs need no MinGW runtime DLL at all, and `-static-libgcc`; the Windows build's licence
string is read from `config.h` (`FFMPEG_LICENSE`, what `avutil_license()` returns) because
the cross-built check program cannot run on the build machine. Revision 2 adds
`--enable-avdevice` (libavdevice with no device: `--disable-everything` leaves none), because
the published `rsmpeg` and `rusty_ffmpeg` link and bind all seven libraries (#458), and is the
first build with the plain configure line in `buildinfo.toml` and `.pc` files that name no path
of the build machine (#445).

## What it depends on

Network access to ffmpeg.org, videolan.org and github.com (sources) and the build tools above.
Nothing in the Rust workspace depends on this directory except through `xtask`.
