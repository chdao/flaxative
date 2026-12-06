#!/usr/bin/env bash
# Real H.264 streams for the stream checks of `flaxative-voice` (`src/h264_check/tests.rs`, #229):
# the self-test's plan (6 frames of `flaxative-video`'s test pattern at 640x360, 30 fps, an IDR
# at frames 0 and 3) encoded by OpenH264 (`h264enc`), NVENC and VAAPI (FFmpeg's `h264_nvenc`
# and `h264_vaapi`), Annex B. Run by hand on a machine with those encoders; the outputs are
# committed under crates/flaxative-voice/tests/fixtures/h264/. Needs `h264enc` (OpenH264's
# console encoder), `ffmpeg` with NVENC and VAAPI, and `cargo`.
#
#   tools/h264-fixtures/make.sh [VAAPI render node, default /dev/dri/renderD128]
set -euo pipefail
root="$(cd "$(dirname "$0")/../.." && pwd)"
out="$root/crates/flaxative-voice/tests/fixtures/h264"
node="${1:-/dev/dri/renderD128}"
W=640 H=360 FPS=30 FRAMES=6 BITRATE=1000000
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
mkdir -p "$out"
cargo run -q -p flaxative-video --example pattern_yuv -- "$W" "$H" "$FRAMES" > "$work/pattern.yuv"

# OpenH264 (bitrates in kbit/s): an IDR every 3 frames, CAVLC, Constrained Baseline, one slice.
cat > "$work/layer0.cfg" <<CFG
FrameWidth $W
FrameHeight $H
FrameRateOut $FPS
ProfileIdc 66
SpatialBitrate $((BITRATE / 1000))
MaxSpatialBitrate 0
SliceMode 0
CFG
cat > "$work/welsenc.cfg" <<CFG
UsageType 1
SourceWidth $W
SourceHeight $H
InputFile $work/pattern.yuv
OutputFile $out/openh264.h264
MaxFrameRate $FPS
FramesToBeEncoded $FRAMES
TemporalLayerNum 1
IntraPeriod 3
EnableSpsPpsIDAddition 0
EnableFrameCropping 1
EntropyCodingModeFlag 0
RCMode 1
TargetBitrate $((BITRATE / 1000))
MaxOverallBitrate 0
EnableDenoise 0
EnableSceneChangeDetection 0
EnableBackgroundDetection 0
EnableAdaptiveQuantization 0
EnableLongTermReference 0
NumLayers 1
LayerCfg $work/layer0.cfg
CFG
(cd "$work" && h264enc welsenc.cfg > "$work/h264enc.log" 2>&1) || { cat "$work/h264enc.log"; exit 1; }

raw=(-f rawvideo -pix_fmt yuv420p -s "${W}x${H}" -r "$FPS" -i "$work/pattern.yuv")
keys=(-force_key_frames 'expr:eq(n,0)+eq(n,3)')
ffmpeg -hide_banner -loglevel error -y "${raw[@]}" -c:v h264_nvenc -profile:v baseline -bf 0 \
  -forced-idr 1 "${keys[@]}" -rc cbr -b:v "$BITRATE" -g 600 -bsf:v h264_mp4toannexb \
  -f h264 "$out/nvenc.h264"
ffmpeg -hide_banner -loglevel error -y -vaapi_device "$node" "${raw[@]}" \
  -vf 'format=nv12,hwupload' -c:v h264_vaapi -profile:v constrained_baseline -bf 0 \
  "${keys[@]}" -rc_mode CBR -b:v "$BITRATE" -g 600 -f h264 "$out/vaapi.h264"
ls -l "$out"
