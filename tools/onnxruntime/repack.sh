#!/usr/bin/env bash
# repack.sh <unpacked-nupkg-dir> <vc-runtime-dir> <out-dir>: repack Microsoft's ONNX Runtime
# for Flaxative.
#
# <unpacked-nupkg-dir> is the `Microsoft.ML.OnnxRuntime` NuGet package of onnxruntime.lock,
# unzipped (the workflow downloads it, checks its SHA-256 against the lock and unzips it).
# <vc-runtime-dir> holds the Visual C++ runtime DLLs of the lock's [vc_runtime.dlls]
# (extract-vc-runtime.sh); each is checked against its SHA-256 again here.
# Writes, per target, <out-dir>/onnxruntime-<version>-r<revision>-<artifact>.tar.gz holding
# only the CPU library (Linux: lib/libonnxruntime.so.1, its soname; Windows:
# bin/onnxruntime.dll and the Visual C++ runtime DLLs it imports), LICENSE,
# ThirdPartyNotices.txt and buildinfo.txt, and prints the `[artifacts.*]` lines for
# onnxruntime.lock. Nothing is rebuilt or changed.
set -euo pipefail

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
lock=${ORT_LOCK:-$here/onnxruntime.lock}

if [ "$#" -ne 3 ]; then
  echo "usage: repack.sh <unpacked-nupkg-dir> <vc-runtime-dir> <out-dir>" >&2
  exit 64
fi
src=$(cd "$1" && pwd)
vc=$(cd "$2" && pwd)
mkdir -p "$3"
out=$(cd "$3" && pwd)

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

version=$(lock_value onnxruntime version)
revision=$(lock_value "" revision)
upstream=$(lock_value upstream url)
[ -n "$version" ] && [ -n "$revision" ] || { echo "repack.sh: cannot read $lock" >&2; exit 1; }
name="onnxruntime-${version}-r${revision}"
vc_version=$(lock_value vc_runtime version)

# The [vc_runtime.dlls] lines, as "<name> <sha256>".
vc_dlls=$(awk '
  /^[[:space:]]*\[/ { current = $0; gsub(/[[:space:]\[\]]/, "", current); next }
  current == "vc_runtime.dlls" && /=/ {
    line = $0
    sub(/#.*/, "", line)
    split(line, kv, "=")
    gsub(/[[:space:]"]/, "", kv[1]); gsub(/[[:space:]"]/, "", kv[2])
    print kv[1], kv[2]
  }' "$lock")
[ -n "$vc_version" ] && [ -n "$vc_dlls" ] || { echo "repack.sh: $lock has no [vc_runtime]" >&2; exit 1; }
while read -r dll sha; do
  [ -f "$vc/$dll" ] || { echo "repack.sh: $vc has no $dll" >&2; exit 1; }
  echo "$sha  $vc/$dll" | sha256sum -c --quiet - || { echo "repack.sh: $dll does not match the lock" >&2; exit 1; }
done <<<"$vc_dlls"

for notice in LICENSE ThirdPartyNotices.txt; do
  [ -f "$src/$notice" ] || { echo "repack.sh: $src has no $notice" >&2; exit 1; }
done

for artifact in linux-x86_64 win-x64; do
  stage="$out/stage-$artifact"
  rm -rf "$stage"
  case "$artifact" in
    linux-x86_64) from="$src/runtimes/linux-x64/native/libonnxruntime.so"; to="lib/libonnxruntime.so.1" ;;
    win-x64) from="$src/runtimes/win-x64/native/onnxruntime.dll"; to="bin/onnxruntime.dll" ;;
  esac
  [ -f "$from" ] || { echo "repack.sh: the package has no $from" >&2; exit 1; }
  mkdir -p "$stage/$(dirname "$to")"
  cp "$from" "$stage/$to"
  cp "$src/LICENSE" "$src/ThirdPartyNotices.txt" "$stage/"
  {
    echo "ONNX Runtime $version (CPU), revision $revision, $artifact"
    echo "licence: MIT"
    echo "upstream: $upstream"
    echo "file: $to (unchanged from the package's ${from#"$src"/})"
  } >"$stage/buildinfo.txt"
  if [ "$artifact" = win-x64 ]; then
    while read -r dll _; do
      cp "$vc/$dll" "$stage/bin/$dll"
      echo "file: bin/$dll (Visual C++ runtime $vc_version, unchanged)" >>"$stage/buildinfo.txt"
    done <<<"$vc_dlls"
  fi
  archive="$out/$name-$artifact.tar.gz"
  tar -C "$stage" --owner=0 --group=0 --sort=name -czf "$archive" \
    "$(dirname "$to")" LICENSE ThirdPartyNotices.txt buildinfo.txt
  rm -rf "$stage"
  echo "==> repack.sh: $archive" >&2
  echo "[artifacts.$artifact]"
  echo "url = \"https://git.forked.io/charles/fluxer-native/releases/download/$name/$(basename "$archive")\""
  echo "sha256 = \"$(sha256sum "$archive" | cut -d' ' -f1)\""
  echo
done
