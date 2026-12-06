#!/usr/bin/env bash
# extract-vc-runtime.sh <VC_redist.x64.exe> <out-dir>: the Visual C++ runtime DLLs that
# onnxruntime.dll imports, taken unchanged from Microsoft's Visual C++ 2015-2022
# Redistributable (onnxruntime.lock's [vc_runtime]; app-local redistribution, Charles
# 2026-12-04).
#
# Checks the installer's SHA-256 against the lock, unpacks it with cabextract (its attached
# container and the MSI payload cabinets are plain cabinets, whose files are named
# `<dll>_amd64`), and writes each DLL of [vc_runtime.dlls] to <out-dir>/<dll> after checking
# its SHA-256 against the lock. Needs cabextract and sha256sum.
set -euo pipefail

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
lock=${ORT_LOCK:-$here/onnxruntime.lock}

if [ "$#" -ne 2 ]; then
  echo "usage: extract-vc-runtime.sh <VC_redist.x64.exe> <out-dir>" >&2
  exit 64
fi
redist=$1
mkdir -p "$2"
out=$(cd "$2" && pwd)

sha=$(sed -n '/^\[vc_runtime\]/,/^\[/s/^sha256 = "\(.*\)"/\1/p' "$lock")
[ -n "$sha" ] || { echo "extract-vc-runtime.sh: $lock has no [vc_runtime] sha256" >&2; exit 1; }
echo "$sha  $redist" | sha256sum -c --quiet - \
  || { echo "extract-vc-runtime.sh: $redist does not match the lock" >&2; exit 1; }

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cabextract -q -d "$work/bundle" "$redist"
awk '
  /^[[:space:]]*\[/ { current = $0; gsub(/[[:space:]\[\]]/, "", current); next }
  current == "vc_runtime.dlls" && /=/ {
    line = $0
    sub(/#.*/, "", line)
    split(line, kv, "=")
    gsub(/[[:space:]"]/, "", kv[1]); gsub(/[[:space:]"]/, "", kv[2])
    print kv[1], kv[2]
  }' "$lock" >"$work/dlls"
[ -s "$work/dlls" ] || { echo "extract-vc-runtime.sh: $lock has no [vc_runtime.dlls]" >&2; exit 1; }
# The payload cabinet that holds the runtime (the bundle's other files are MSIs and UI).
cab=""
for file in "$work"/bundle/*; do
  if cabextract -l "$file" 2>/dev/null | grep -q ' vcruntime140\.dll_amd64$'; then
    cab=$file
    break
  fi
done
[ -n "$cab" ] || { echo "extract-vc-runtime.sh: no cabinet with vcruntime140.dll" >&2; exit 1; }
while read -r dll want; do
  cabextract -q -d "$work/dlls.d" -F "${dll}_amd64" "$cab"
  [ -f "$work/dlls.d/${dll}_amd64" ] || { echo "extract-vc-runtime.sh: no $dll" >&2; exit 1; }
  echo "$want  $work/dlls.d/${dll}_amd64" | sha256sum -c --quiet - \
    || { echo "extract-vc-runtime.sh: $dll does not match the lock" >&2; exit 1; }
  cp "$work/dlls.d/${dll}_amd64" "$out/$dll"
  echo "==> extract-vc-runtime.sh: $out/$dll" >&2
done <"$work/dlls"
