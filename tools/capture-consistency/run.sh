#!/usr/bin/env bash
# run.sh — the capture-side consistency check of #589, headless.
#
#   tools/capture-consistency/run.sh <src-width> <src-height> <src-fps> [--target WxH@fps]
#       [--seconds N] [--load N] [--cpus LIST] [--expect-clean] [--chain] [--dmabuf[=linear]]
#       [--setting 720p|1080p|1440p|source]
#
# Starts, all private to this run: a D-Bus session bus, a PipeWire daemon (its own runtime
# dir, no session manager, no devices), a synthetic video source (`flaxative-capture`'s example
# `solid_source`: frame n is one solid colour) and a stand-in ScreenCast portal (fake_portal.py). Then it runs
# `flaxative-capture`'s `portal_consistency` test, which captures that source through the real
# Wayland path (libwebrtc's portal capturer and PipeWire stream) and checks every frame.
# `--load N` keeps N cores busy meanwhile (at nice 19). `--cpus LIST` pins the whole run
# (daemons, source, test, load) to those CPUs (taskset), so a few load processes put the
# pipeline under pressure without loading the rest of the machine; keep runs under load short
# on a shared machine. Nothing touches the desktop or its PipeWire.
#
# `--chain` measures the whole sender instead (#589, second round): the source's every row
# carries its frame number (`RowCounter`), and `flaxative-voice`'s `sender_consistency` test
# checks every frame row by row as libwebrtc hands it over, after conversion, and as a viewer
# decodes it after the screen share's H.264 encoder and a local `livekit-server --dev`
# (FLUXER_LIVEKIT_URL, default ws://127.0.0.1:7880, signed with FLUXER_LIVEKIT_KEY and
# FLUXER_LIVEKIT_SECRET, default the dev pair; `cargo xtask livekit-server -- tools/capture-consistency/run.sh …`
# runs it against a server of its own; SC_BACKEND, SC_BITRATE as that test
# documents). The target is the published size and rate.
#
# `--dmabuf` replaces the source with `dmabuf_source.c` (built here with cc): the same
# row-counter frames, rendered with GL into DMA-BUFs on the GPU and shared the way a
# compositor's screencast shares them (KWin on NVIDIA: glFinish, then queue), so libwebrtc
# takes its DMA-BUF path (EGL import, glReadPixels) instead of MemFd. `--dmabuf=linear` offers
# only the LINEAR modifier. Needs pkg-config's libpipewire-0.3, gbm, egl, glesv2 and libdrm,
# and a GPU render node (FLUXER_CC_RENDER_NODE, default /dev/dri/renderD128). Implies the
# row-counter frames: with --chain they are checked at every stage, without it as captured
# (`portal_consistency` with FLUXER_PORTAL_ROWS=1: black rows anywhere count as `banded`).
# `DMABUF_SOURCE_SYNC=none` makes the source queue each buffer without waiting for the GPU,
# as KWin does for a consumer without SPA_META_SyncTimeline (#589, the black band); see
# dmabuf_source.c. A consumer that offers no modifier gets MemFd buffers from it.
#
# `--setting` (with --chain, #876) sizes the share as the app does for that resolution
# setting: the capture is asked for the preset's box and the share is published at the size
# the capture delivers, fitted to the preset; the source size is the "monitor". The target's
# size is then unused (its frame rate still counts). See `sender_consistency`'s SC_SETTING.
#
# Uses CARGO_TARGET_DIR and CARGO_BUILD_JOBS from the environment.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
src_w=$1 src_h=$2 src_fps=$3
shift 3
target=1920x1080@60 seconds=10 load=0 clean=0 chain=0 dmabuf= cpus=
while [ $# -gt 0 ]; do
  case $1 in
    --target) target=$2; shift 2 ;;
    --seconds) seconds=$2; shift 2 ;;
    --load) load=$2; shift 2 ;;
    --cpus) cpus=$2; shift 2 ;;
    --expect-clean) clean=1; shift ;;
    --chain) chain=1; shift ;;
    --setting) export SC_SETTING=$2; shift 2 ;;
    --dmabuf) dmabuf=any; shift ;;
    --dmabuf=linear) dmabuf=linear; shift ;;
    *) echo "run.sh: unknown argument $1" >&2; exit 2 ;;
  esac
done

if [ -z "${FLUXER_CC_INNER:-}" ]; then
  # Build first, outside the private session.
  cargo build -p flaxative-capture --example solid_source --manifest-path "$root/Cargo.toml" >&2
  if [ $chain = 1 ]; then
    cargo test -p flaxative-voice --test sender_consistency --no-run --manifest-path "$root/Cargo.toml" >&2
  else
    cargo test -p flaxative-capture --test portal_consistency --no-run --manifest-path "$root/Cargo.toml" >&2
  fi
  if [ -n "$dmabuf" ]; then
    # shellcheck disable=SC2046
    cc -O2 -Wall -o "${CARGO_TARGET_DIR:-$root/target}/dmabuf_source" "$here/dmabuf_source.c" \
      $(pkg-config --cflags --libs libpipewire-0.3 gbm egl glesv2 libdrm) >&2
  fi
  FLUXER_CC_INNER=1 exec ${cpus:+taskset -c "$cpus"} dbus-run-session -- "$0" "$src_w" "$src_h" "$src_fps" \
    --target "$target" --seconds "$seconds" --load "$load" $([ $clean = 1 ] && echo --expect-clean) \
    $([ $chain = 1 ] && echo --chain) ${dmabuf:+--dmabuf$([ "$dmabuf" = linear ] && echo =linear)}
fi

work=$(mktemp -d)
pids=()
cleanup() {
  for p in "${pids[@]}"; do kill "$p" 2>/dev/null || true; done
  wait 2>/dev/null || true
  rm -rf "$work"
}
trap cleanup EXIT

export PIPEWIRE_RUNTIME_DIR=$work
unset PIPEWIRE_REMOTE
pipewire >"$work/pipewire.log" 2>&1 &
pids+=($!)
for _ in $(seq 100); do [ -S "$work/pipewire-0" ] && break; sleep 0.05; done
[ -S "$work/pipewire-0" ] || { echo "run.sh: private PipeWire did not start" >&2; cat "$work/pipewire.log" >&2; exit 1; }

if [ -n "$dmabuf" ]; then
  "${CARGO_TARGET_DIR:-$root/target}/dmabuf_source" "$src_w" "$src_h" "$src_fps" "$work/source-node" \
    "${FLUXER_CC_RENDER_NODE:-/dev/dri/renderD128}" "$dmabuf" >"$work/source.log" 2>&1 &
else
  "${CARGO_TARGET_DIR:-$root/target}/debug/examples/solid_source" "$src_w" "$src_h" "$src_fps" \
    "$work/source-node" $([ $chain = 1 ] && echo rows) >"$work/source.log" 2>&1 &
fi
pids+=($!)
node=
for _ in $(seq 200); do
  node=$(pw-dump 2>/dev/null | python3 -I -c '
import json, sys
for o in json.load(sys.stdin):
    p = o.get("info", {}).get("props", {})
    if o.get("type") == "PipeWire:Interface:Node" and p.get("node.name") == "fluxer-consistency":
        print(o["id"]); break' || true)
  [ -n "$node" ] && break
  sleep 0.05
done
[ -n "$node" ] || { echo "run.sh: the source has no node" >&2; cat "$work/source.log" >&2; exit 1; }
echo "$node" >"$work/node"

python3 -I "$here/fake_portal.py" "$work/pipewire-0" "$work/node" >"$work/portal.log" 2>&1 &
pids+=($!)
for _ in $(seq 100); do grep -q ready "$work/portal.log" 2>/dev/null && break; sleep 0.05; done

# No session manager: link the source to whatever video input appears.
(
  while true; do
    for out in $(pw-link -o 2>/dev/null | grep '^fluxer-consistency:' || true); do
      for in in $(pw-link -i 2>/dev/null | grep -v '^fluxer-consistency:' || true); do
        pw-link "$out" "$in" 2>/dev/null || true
      done
    done
    sleep 0.2
  done
) &
pids+=($!)

for _ in $(seq "$load"); do
  nice -n 19 bash -c 'while :; do :; done' &
  pids+=($!)
done

if [ -n "${FLUXER_CC_CONSUMER:-}" ]; then NODE=$node bash -c "$FLUXER_CC_CONSUMER"; exit; fi
if [ $chain = 1 ]; then
  size=${target%@*} fps=${target#*@}
  XDG_SESSION_TYPE=wayland WAYLAND_DISPLAY=fluxer-consistency-none \
    FLUXER_SENDER_CONSISTENCY=1 SC_SOURCE=capture SC_SIZE=$size SC_FPS=$fps SC_SECONDS=$seconds \
    SC_EXPECT_CLEAN=$clean \
    cargo test -q -p flaxative-voice --test sender_consistency --manifest-path "$root/Cargo.toml" \
      -- --ignored --nocapture 2>&1 | grep -v '^$'
status=${PIPESTATUS[0]}
grep -E 'dmabuf_source: (fixating|buffer fd|memfd buffer|sync|.*modifiers|the consumer)' "$work/source.log" | sort -u | head -6 >&2 || true
exit "$status"
  status=${PIPESTATUS[0]}
  # Which buffers the source shared (DMA-BUF modifier or MemFd).
  grep -E 'dmabuf_source: (fixating|buffer fd|memfd buffer|sync|.*modifiers|the consumer)' "$work/source.log" | sort -u | head -6 >&2 || true
  exit "$status"
fi
XDG_SESSION_TYPE=wayland WAYLAND_DISPLAY=fluxer-consistency-none \
  FLUXER_PORTAL_CONSISTENCY=1 FLUXER_PORTAL_TARGET=$target FLUXER_PORTAL_SECONDS=$seconds \
  FLUXER_PORTAL_EXPECT_CLEAN=$clean FLUXER_PORTAL_DUMP=${FLUXER_PORTAL_DUMP:-} \
  FLUXER_PORTAL_ROWS=$([ -n "$dmabuf" ] && echo 1 || echo 0) \
  cargo test -q -p flaxative-capture --test portal_consistency --manifest-path "$root/Cargo.toml" \
    -- --ignored --nocapture 2>&1 | grep -v '^$'
status=${PIPESTATUS[0]}
grep -E 'dmabuf_source: (fixating|buffer fd|memfd buffer|sync|.*modifiers|the consumer)' "$work/source.log" | sort -u | head -6 >&2 || true
exit "$status"
