#!/usr/bin/env bash
# build.sh <linux|windows> <out-dir>: build the eSpeak NG Flaxative ships (read aloud).
#
# Downloads the source pinned in espeak-ng.lock (refusing a SHA-256 mismatch), builds eSpeak NG
# without audio output, sonic, klatt, speechplayer, async or MBROLA (the translator, the
# phoneme code and the formant voice stay; samples come back through the synth callback), and
# compiles its dictionaries with the Linux build's own `espeak-ng`. All of the data ships: a
# pruned set crashed eSpeak NG on text in a script whose dictionary was missing.
#
# Writes <out-dir>/espeak-ng-<version>-r<revision>-<artifact>.tar.gz (artifact: linux-x86_64 or
# win-x64) holding lib/ (libespeak-ng.so.1, or on Windows the MSVC import library
# espeak-ng.lib), bin/ (Windows: libespeak-ng.dll), espeak-ng-data/ and buildinfo.txt (version,
# flags, data files), copies the source tarball next to it, and prints the SHA-256 lines for
# espeak-ng.lock.
#
# Runs on Ubuntu 22.04 (the glibc baseline of the Linux package) with build-essential autoconf
# automake libtool pkg-config curl ca-certificates, and for windows mingw-w64 and llvm
# (llvm-dlltool). JOBS (default 4) sets the parallelism; ESPEAK_SOURCES caches the tarball.
set -euo pipefail

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
lock="$here/espeak-ng.lock"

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

# The configure flags (spec §8.1; `--without-audio` is spelled `--without-pcaudiolib`).
FLAGS=(--without-pcaudiolib --without-sonic --without-klatt --without-speechplayer
  --without-async --without-mbrola)
# `key = "value"` (or a bare number) of [section] in the lock; section "" is the top level.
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

version=$(lock_value espeak_ng version)
revision=$(lock_value "" revision)
url=$(lock_value espeak_ng source_url)
sha=$(lock_value espeak_ng source_sha256)
[ -n "$version" ] && [ -n "$revision" ] && [ -n "$url" ] && [ -n "$sha" ] \
  || { echo "build.sh: cannot read $lock" >&2; exit 1; }
name="espeak-ng-${version}-r${revision}"

work=${WORK_DIR:-$out/work-$target}
sources=${ESPEAK_SOURCES:-$out/sources}
stage="$work/stage"
rm -rf "$work"
mkdir -p "$work" "$sources" "$stage/lib"

# The tarball keeps its commit name; the release copy is named after the version.
tarball="$sources/espeak-ng-$version.tar.gz"
if [ ! -f "$tarball" ] || [ "$(sha256sum "$tarball" | cut -d' ' -f1)" != "$sha" ]; then
  echo "==> build.sh: downloading $url" >&2
  curl --fail --silent --show-error --location --retry 3 -o "$tarball.partial" "$url"
  mv "$tarball.partial" "$tarball"
fi
actual=$(sha256sum "$tarball" | cut -d' ' -f1)
if [ "$actual" != "$sha" ]; then
  echo "build.sh: $url has SHA-256 $actual, expected $sha" >&2
  rm -f "$tarball"
  exit 1
fi

# The native build: the library (Linux), the dictionary compiler, and the compiled data.
native="$work/native"
mkdir -p "$native"
tar -xzf "$tarball" -C "$native" --strip-components=1
(
  cd "$native"
  ./autogen.sh >&2
  ./configure --prefix="$work/native-install" "${FLAGS[@]}" >&2
  make -j "$jobs" >&2
  make install >&2
)
data_src="$work/native-install/share/espeak-ng-data"

if [ "$target" = linux ]; then
  cp "$(readlink -f "$work/native-install/lib/libespeak-ng.so.1")" "$stage/lib/libespeak-ng.so.1"
  strip --strip-unneeded "$stage/lib/libespeak-ng.so.1"
  newest=$(objdump -T "$stage/lib/libespeak-ng.so.1" | grep -o 'GLIBC_[0-9.]*' | sort -uV | tail -1)
  echo "==> build.sh: libespeak-ng.so.1 needs $newest" >&2
else
  # The library only, cross-built with mingw-w64 as a DLL; then an MSVC import library from
  # its exports, so an MSVC-built Rust program links it (as tools/ffmpeg/build.sh does).
  cross="$work/cross"
  mkdir -p "$cross"
  tar -xzf "$tarball" -C "$cross" --strip-components=1
  (
    cd "$cross"
    ./autogen.sh >&2
    ./configure --host=x86_64-w64-mingw32 --prefix="$work/cross-install" "${FLAGS[@]}" >&2
    # libtool builds a DLL only when told the library has no undefined symbols.
    make -j "$jobs" src/libespeak-ng.la LDFLAGS="-no-undefined -static-libgcc" >&2
  )
  dll=$(find "$cross/src/.libs" -maxdepth 1 -name 'libespeak-ng*.dll' | head -1)
  [ -n "$dll" ] || { echo "build.sh: no DLL was built" >&2; exit 1; }
  mkdir -p "$stage/bin"
  cp "$dll" "$stage/bin/libespeak-ng.dll"
  x86_64-w64-mingw32-strip --strip-unneeded "$stage/bin/libespeak-ng.dll"
  dlltool=$(command -v llvm-dlltool || ls /usr/bin/llvm-dlltool-* 2>/dev/null | head -1)
  [ -n "$dlltool" ] || { echo "build.sh: llvm-dlltool is required for windows" >&2; exit 1; }
  # Read whole, never through a pipe a reader closes early (pipefail would see SIGPIPE).
  headers=$(x86_64-w64-mingw32-objdump -p "$stage/bin/libespeak-ng.dll")
  {
    echo "LIBRARY libespeak-ng.dll"
    echo "EXPORTS"
    awk '/\[Ordinal\/Name Pointer\] Table/ { on = 1; next } on && NF == 0 { on = 0 } on { print $NF }' <<<"$headers"
  } >"$work/espeak-ng.def"
  grep -qx espeak_TextToPhonemes "$work/espeak-ng.def" \
    || { echo "build.sh: the DLL does not export espeak_TextToPhonemes" >&2; exit 1; }
  "$dlltool" -m i386:x86-64 -d "$work/espeak-ng.def" -D libespeak-ng.dll -l "$stage/lib/espeak-ng.lib"
  if grep -qi 'DLL Name: lib\(gcc\|winpthread\|stdc\)' <<<"$headers"; then
    echo "build.sh: the DLL needs a MinGW runtime DLL" >&2
    exit 1
  fi
fi

# All of eSpeak NG's compiled data. Pruning it to Fluxer's 34 languages crashed eSpeak NG:
# text in another script (Telugu, Bengali, …) makes it switch to that language, and with the
# dictionary missing it read freed memory (SIGSEGV in espeak_TextToPhonemes; read aloud,
# found by `hostile_text_never_panics`). The whole set is about 18 MB.
mkdir -p "$stage/espeak-ng-data"
cp -R "$data_src/." "$stage/espeak-ng-data/"

{
  echo "eSpeak NG $version (commit $(lock_value espeak_ng commit)), revision $revision, $artifact"
  echo "licence: GPL-3.0-or-later"
  echo "source: $url"
  echo "source_sha256: $sha"
  echo "configure: ${FLAGS[*]}"
  echo "data:"
  (cd "$stage" && find espeak-ng-data -type f | LC_ALL=C sort | sed 's/^/  /')
} >"$stage/buildinfo.txt"

archive="$out/$name-$artifact.tar.gz"
tar -C "$stage" --owner=0 --group=0 --sort=name -czf "$archive" \
  lib $( [ -d "$stage/bin" ] && echo bin ) espeak-ng-data buildinfo.txt
cp "$tarball" "$out/"
echo "==> build.sh: $archive" >&2
echo "[artifacts.$artifact]"
echo "url = \"https://git.forked.io/charles/fluxer-native/releases/download/$name/$(basename "$archive")\""
echo "sha256 = \"$(sha256sum "$archive" | cut -d' ' -f1)\""
