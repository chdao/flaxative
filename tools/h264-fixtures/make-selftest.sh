#!/usr/bin/env bash
# H.264 streams for the hardware encoder self-test's own tests (`flaxative-voice`,
# `src/selftest/tests.rs`, #888): the self-test's frame plan at 256x144, 30 fps, 300 kbit/s
# (half a second of warm-up, a second at 30 fps with an IDR asked for half-way, a second at
# 15 fps) of `selftest::pattern::DetailPattern`, encoded by x264 (Baseline, zerolatency,
# VBV at half a second). FFmpeg's libx264 rate control ignores timestamps, so the half-rate
# second is encoded on its own, at the bitrate a frame-rate-aware rate control would give
# each of its frames (twice the per-frame budget):
#
# - selftest-good.h264:    the target in both phases.
# - selftest-cfr.h264:     the #888 defect: the half-rate second at the per-frame budget of
#                          the full rate, so half the bitrate.
# - selftest-starved.h264: 40 % of the target throughout: blocky.
#
# Run by hand; the outputs are committed under crates/flaxative-voice/tests/fixtures/h264/.
# Needs `ffmpeg` with libx264 and `cargo`.
set -euo pipefail
root="$(cd "$(dirname "$0")/../.." && pwd)"
out="$root/crates/flaxative-voice/tests/fixtures/h264"
W=256 H=144 FPS=30
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
FLUXER_SELFTEST_DUMP="$work/pattern.yuv:${W}x${H}@${FPS}" \
  cargo test -q --release -p flaxative-voice --lib selftest::tests::dump_pattern -- --ignored >/dev/null
frame=$((W * H * 3 / 2))
split=$((FPS * 3 / 2)) # warm-up and phase A; phase B after
head -c $((split * frame)) "$work/pattern.yuv" > "$work/a.yuv"
tail -c +$((split * frame + 1)) "$work/pattern.yuv" > "$work/b.yuv"
encode() { # <yuv> <kbit/s> <keyframe expr> <out>
  ffmpeg -hide_banner -loglevel error -y -f rawvideo -pix_fmt yuv420p -s "${W}x${H}" \
    -framerate "$FPS" -i "$1" -c:v libx264 -profile:v baseline -preset veryfast \
    -tune zerolatency -b:v "${2}k" -maxrate "${2}k" -bufsize "$(($2 / 2))k" -g 100000 \
    -sc_threshold 0 -force_key_frames "$3" -x264-params repeat-headers=1 -f h264 "$4"
}
keys="expr:eq(n,0)+eq(n,$FPS)"
# Phase B's segment starts with an IDR of its own, which costs its second some bits: its
# bitrates are set so that the second lands on the target (good) or half of it (cfr).
encode "$work/a.yuv" 300 "$keys" "$work/a300.h264"
encode "$work/b.yuv" "${GOOD_B:-480}" "expr:eq(n,0)" "$work/b-good.h264"
encode "$work/b.yuv" "${CFR_B:-200}" "expr:eq(n,0)" "$work/b-cfr.h264"
encode "$work/a.yuv" 120 "$keys" "$work/a120.h264"
encode "$work/b.yuv" 190 "expr:eq(n,0)" "$work/b120.h264"
cat "$work/a300.h264" "$work/b-good.h264" > "$out/selftest-good.h264"
cat "$work/a300.h264" "$work/b-cfr.h264" > "$out/selftest-cfr.h264"
cat "$work/a120.h264" "$work/b120.h264" > "$out/selftest-starved.h264"
ls -l "$out"/selftest-*.h264
