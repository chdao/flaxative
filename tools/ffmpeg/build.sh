#!/usr/bin/env bash
# build.sh <linux|windows> <out-dir>: build the LGPL FFmpeg that Flaxative ships.
#
# Downloads the three sources pinned in ffmpeg.lock (FFmpeg, dav1d, nv-codec-headers) and
# refuses a SHA-256 mismatch, builds dav1d as a static PIC library (folded into libavcodec, so
# it adds no file), installs nv-codec-headers, then configures FFmpeg with
# configure-flags.txt and refuses a config.h that enables GPL, nonfree or version 3 code.
#
# Writes <out-dir>/ffmpeg-<version>-r<revision>-<artifact>.tar.gz (artifact: linux-x86_64 or
# win-x64) holding include/, lib/ (the .so files with their soname links, or MSVC import
# libraries .lib on Windows), bin/ (Windows DLLs), lib/pkgconfig/ (relocatable: paths are
# relative to ${pcfiledir}) and buildinfo.toml, and copies the source tarballs next to it.
# Prints the SHA-256 lines for ffmpeg.lock.
#
# Runs on Ubuntu 22.04 (the glibc baseline of the Linux package; .forgejo/workflows/ffmpeg.yaml)
# with: build-essential nasm meson ninja-build pkg-config curl ca-certificates xz-utils
# libva-dev patchelf, and for windows: mingw-w64 and llvm (llvm-dlltool). `cargo xtask ffmpeg build`
# runs this script. JOBS (default 4) sets the parallelism; FFMPEG_SOURCES caches the tarballs.
set -euo pipefail

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
lock="$here/ffmpeg.lock"
flags_file="$here/configure-flags.txt"

if [ "$#" -ne 2 ]; then
  echo "usage: build.sh <linux|windows> <out-dir>" >&2
  exit 64
fi
target=$1
mkdir -p "$2"
out=$(cd "$2" && pwd)
jobs=${JOBS:-4}

case "$target" in
  linux) artifact=linux-x86_64 ;;
  windows) artifact=win-x64 ;;
  *) echo "build.sh: target must be linux or windows, not $target" >&2; exit 64 ;;
esac

# `key = "value"` (or a bare number) of [section] in ffmpeg.lock; section "" is the top level.
lock_value() {
  awk -v section="$1" -v key="$2" '
    /^[[:space:]]*\[/ { current = $0; gsub(/[[:space:]\[\]]/, "", current); next }
    current == section {
      line = $0
      sub(/#.*/, "", line)
      split(line, kv, "=")
      name = kv[1]; gsub(/[[:space:]]/, "", name)
      if (name == key) {
        value = substr(line, index(line, "=") + 1)
        gsub(/^[[:space:]"]+|[[:space:]"]+$/, "", value)
        print value
        exit
      }
    }' "$lock"
}

ffmpeg_version=$(lock_value ffmpeg version)
revision=$(lock_value "" revision)
[ -n "$ffmpeg_version" ] && [ -n "$revision" ] || { echo "build.sh: cannot read $lock" >&2; exit 1; }
name="ffmpeg-${ffmpeg_version}-r${revision}"

work=${WORK_DIR:-$out/work-$target}
sources=${FFMPEG_SOURCES:-$out/sources}
deps="$work/deps"
stage="$work/stage"
rm -rf "$work"
mkdir -p "$work" "$sources" "$deps" "$stage"

# fetch <section>: the verified tarball of that source, downloaded once into $sources.
fetch() {
  local url sha file
  url=$(lock_value "$1" source_url)
  sha=$(lock_value "$1" source_sha256)
  file="$sources/$(basename "$url")"
  if [ ! -f "$file" ] || [ "$(sha256sum "$file" | cut -d' ' -f1)" != "$sha" ]; then
    echo "==> build.sh: downloading $url" >&2
    curl --fail --silent --show-error --location --retry 3 -o "$file.partial" "$url"
    mv "$file.partial" "$file"
  fi
  local actual
  actual=$(sha256sum "$file" | cut -d' ' -f1)
  if [ "$actual" != "$sha" ]; then
    echo "build.sh: $url has SHA-256 $actual, expected $sha" >&2
    rm -f "$file"
    exit 1
  fi
  echo "$file"
}

ffmpeg_tar=$(fetch ffmpeg)
dav1d_tar=$(fetch dav1d)
nvh_tar=$(fetch nv_codec_headers)

for tarball in "$ffmpeg_tar" "$dav1d_tar" "$nvh_tar"; do
  tar -xf "$tarball" -C "$work"
done
ffmpeg_src="$work/ffmpeg-${ffmpeg_version}"
dav1d_src=$(find "$work" -maxdepth 1 -type d -name 'dav1d-*' | head -1)
nvh_src=$(find "$work" -maxdepth 1 -type d -name 'nv-codec-headers-*' | head -1)

# dav1d: static and position independent, linked into libavcodec.
meson_args=(--prefix="$deps" --libdir=lib --buildtype=release --default-library=static
  -Db_pic=true -Denable_tools=false -Denable_tests=false -Denable_examples=false)
if [ "$target" = windows ]; then
  cat >"$work/mingw.cross" <<'EOF'
[binaries]
c = 'x86_64-w64-mingw32-gcc'
cpp = 'x86_64-w64-mingw32-g++'
ar = 'x86_64-w64-mingw32-ar'
strip = 'x86_64-w64-mingw32-strip'
windres = 'x86_64-w64-mingw32-windres'

[host_machine]
system = 'windows'
cpu_family = 'x86_64'
cpu = 'x86_64'
endian = 'little'
EOF
  meson_args+=(--cross-file "$work/mingw.cross")
fi
meson setup "${meson_args[@]}" "$work/dav1d-build" "$dav1d_src" >&2
ninja -j "$jobs" -C "$work/dav1d-build" install >&2

# nv-codec-headers: headers and ffnvcodec.pc only.
make -C "$nvh_src" PREFIX="$deps" install >&2

# The flags of [common] and of [$target], one argument per line.
flags=()
while IFS= read -r line; do
  flags+=("$line")
done < <(awk -v target="$target" '
  /^[[:space:]]*(#|$)/ { next }
  /^\[/ { section = $0; gsub(/[\[\]]/, "", section); next }
  section == "common" || section == target { print }' "$flags_file")

# pkg-config finds dav1d and ffnvcodec in $deps, and on Linux libva from the system; a cross
# build sees only $deps (and runs the build machine's pkg-config, not a mingw-prefixed one).
pc_libdir="$deps/lib/pkgconfig"
[ "$target" = windows ] || pc_libdir="$pc_libdir:/usr/lib/x86_64-linux-gnu/pkgconfig:/usr/share/pkgconfig"
cd "$ffmpeg_src"
PKG_CONFIG_PATH="$deps/lib/pkgconfig" PKG_CONFIG_LIBDIR="$pc_libdir" \
  ./configure --prefix="$stage" --pkg-config=pkg-config --pkg-config-flags=--static \
  --extra-cflags="-I$deps/include" "${flags[@]}" >&2
# A plain line a person can paste: no flag holds a space, quote or other shell character.
configure_line="./configure ${flags[*]}"

# The licence gate: the build stays LGPL v2.1 or later.
for forbidden in CONFIG_GPL CONFIG_NONFREE CONFIG_VERSION3; do
  if grep -q "^#define $forbidden 1" config.h; then
    echo "build.sh: config.h has $forbidden 1; the shipped FFmpeg must be LGPL v2.1+" >&2
    exit 1
  fi
done
license=$(sed -n 's/^#define FFMPEG_LICENSE "\(.*\)"$/\1/p' config.h)

make -j "$jobs" >&2
make install >&2

if [ "$target" = linux ]; then
  # avutil_license() of the built library, from a check program linked against it.
  printf '#include <stdio.h>\n#include <libavutil/avutil.h>\nint main(void){puts(avutil_license());return 0;}\n' >"$work/license.c"
  gcc -I"$stage/include" "$work/license.c" -L"$stage/lib" -lavutil -o "$work/license"
  license=$(LD_LIBRARY_PATH="$stage/lib" "$work/license")
  strip --strip-unneeded "$stage"/lib/*.so.*.*
  for so in "$stage"/lib/*.so.*.*; do
    patchelf --set-rpath '$ORIGIN' "$so"
  done
else
  # MSVC import libraries (avcodec.lib, …) from FFmpeg's .def files, so that rusty_ffmpeg can
  # link the DLLs from an MSVC-built Rust program. The .exe check program cannot run here, so
  # the licence is FFMPEG_LICENSE of config.h, the string avutil_license() returns.
  dlltool=$(command -v llvm-dlltool || ls /usr/bin/llvm-dlltool-* 2>/dev/null | head -1)
  [ -n "$dlltool" ] || { echo "build.sh: llvm-dlltool is required for windows" >&2; exit 1; }
  for def in "$stage"/lib/*.def; do
    base=$(basename "$def" .def)          # avcodec-62
    lib=${base%-*}                        # avcodec
    "$dlltool" -m i386:x86-64 -d "$def" -D "$base.dll" -l "$stage/lib/$lib.lib"
  done
  x86_64-w64-mingw32-strip --strip-unneeded "$stage"/bin/*.dll
  # MinGW's own import libraries and the copies FFmpeg's install puts next to the DLLs.
  rm -f "$stage"/lib/*.dll.a "$stage"/lib/*.def "$stage"/bin/*.lib
fi
case "$license" in
  *LGPL*) ;;
  *) echo "build.sh: the built FFmpeg says its licence is '$license', not LGPL" >&2; exit 1 ;;
esac

# Relocatable pkg-config files: the stage becomes ${pcfiledir}/../.., and the flags naming
# $deps (dav1d, folded into libavcodec, and the nv-codec-headers, neither in the archive) go,
# so no path of the build machine remains.
for pc in "$stage"/lib/pkgconfig/*.pc; do
  sed -i -e "s#$stage#\${pcfiledir}/../..#g" -e "s#[[:space:]]*-[LI]$deps/[^[:space:]]*##g" "$pc"
  if grep -q "$work" "$pc"; then
    echo "build.sh: $pc still names $work" >&2
    exit 1
  fi
done
rm -rf "$stage/share"

{
  echo "version = \"$ffmpeg_version\""
  echo "revision = $revision"
  echo "target = \"$artifact\""
  echo "license = \"$license\""
  echo "configure = '''$configure_line'''"
  echo
  for section in ffmpeg dav1d nv_codec_headers; do
    echo "[$section]"
    echo "version = \"$(lock_value $section version)\""
    echo "source_url = \"$(lock_value $section source_url)\""
    echo "source_sha256 = \"$(lock_value $section source_sha256)\""
    echo
  done
} >"$stage/buildinfo.toml"

archive="$out/$name-$artifact.tar.gz"
tar -C "$stage" -czf "$archive" include lib $( [ -d "$stage/bin" ] && echo bin ) buildinfo.toml
cp "$ffmpeg_tar" "$dav1d_tar" "$nvh_tar" "$out/"
echo "==> build.sh: $archive" >&2
echo "[artifacts.$artifact]"
echo "url = \"https://git.forked.io/charles/fluxer-native/releases/download/$name/$(basename "$archive")\""
echo "sha256 = \"$(sha256sum "$archive" | cut -d' ' -f1)\""
