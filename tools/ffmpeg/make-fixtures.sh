#!/usr/bin/env bash
# The exact commands that produced crates/flaxative-media-playback/tests/fixtures/ (plan Task 64).
#
# Run with any ffmpeg that has libx264, libvpx-vp9, libopus and libaom (a distribution build is
# fine): the encoders only make test data. The files are data; no GPL code is linked or shipped.
# Each clip is one second of `testsrc2` at 64x64 and 15 fps (a keyframe every 15 frames), with
# a 440 Hz tone where the container carries audio, and must stay at or under 20 KB.
set -euo pipefail

out="${1:-$(dirname "$0")/../../crates/flaxative-media-playback/tests/fixtures}"
mkdir -p "$out"
common=(-hide_banner -loglevel error -y -fflags +bitexact -flags:v +bitexact -flags:a +bitexact
        -f lavfi -i testsrc2=size=64x64:rate=15:duration=1)
tone=(-f lavfi -i sine=frequency=440:sample_rate=48000:duration=1)

ffmpeg "${common[@]}" "${tone[@]}" -map 0:v -map 1:a \
  -c:v libx264 -preset veryslow -profile:v main -pix_fmt yuv420p -g 15 -crf 32 \
  -c:a aac -b:a 24k -ac 1 -movflags +faststart \
  "$out/h264_aac_64x64.mp4"

ffmpeg "${common[@]}" "${tone[@]}" -map 0:v -map 1:a \
  -c:v libvpx-vp9 -b:v 0 -crf 45 -g 15 -pix_fmt yuv420p -row-mt 0 -threads 1 \
  -c:a libopus -b:a 16k -ac 1 \
  "$out/vp9_opus_64x64.webm"

ffmpeg "${common[@]}" \
  -c:v libaom-av1 -crf 50 -b:v 0 -g 15 -cpu-used 8 -pix_fmt yuv420p -threads 1 \
  "$out/av1_64x64.webm"

ls -l "$out"

# The devserver's video fixtures (plan Task 68), served under /media/ for the `textchat`
# scenario's video attachment and GIFV embed. Each at or under 40 KB.
media="${2:-$(dirname "$0")/../../fixtures/media}"
mkdir -p "$media"
ffmpeg -hide_banner -loglevel error -y -fflags +bitexact -flags:v +bitexact -flags:a +bitexact \
  -f lavfi -i testsrc2=size=320x180:rate=15:duration=2 \
  -f lavfi -i sine=frequency=440:sample_rate=48000:duration=2 -map 0:v -map 1:a \
  -c:v libx264 -preset veryslow -profile:v main -pix_fmt yuv420p -g 15 -crf 36 \
  -c:a aac -b:a 24k -ac 2 -movflags +faststart \
  "$media/clip_h264_aac.mp4"

# A GIFV is a silent looping MP4 (Tenor's `mp4`).
ffmpeg -hide_banner -loglevel error -y -fflags +bitexact -flags:v +bitexact \
  -f lavfi -i testsrc2=size=240x136:rate=15:duration=2 \
  -c:v libx264 -preset veryslow -profile:v main -pix_fmt yuv420p -g 15 -crf 36 -an \
  -movflags +faststart \
  "$media/gifv_h264.mp4"

# A three-minute audio attachment (Daily use 25): a 440 Hz tone in Ogg Opus, served by the
# devserver for an attachment named `three_minutes.ogg`. About 130 KB.
ffmpeg -hide_banner -loglevel error -y -fflags +bitexact -flags:a +bitexact \
  -f lavfi -i sine=frequency=440:sample_rate=48000:duration=180 \
  -c:a libopus -b:a 6k -ac 1 -application audio \
  "$media/three_minutes.ogg"

# A long soundboard sound (#1161): a 330 Hz tone in Ogg Vorbis, 10 s, the devserver's
# `soundboard_long` scenario's airhorn, long enough to be heard being cut short. About 20 KB.
ffmpeg -hide_banner -loglevel error -y -fflags +bitexact -flags:a +bitexact \
  -f lavfi -i sine=frequency=330:sample_rate=48000:duration=10 \
  -c:a libvorbis -q:a 0 -ac 1 \
  "$media/ten_seconds.ogg"

# Soundboard sounds that arrive while they play (the devserver's `soundboard_stream`
# scenario): a 2 s 523 Hz tone as uncompressed WAV (8 kHz mono, about 32 KB; the server's sounds
# are WAV) and a 2 s 440 Hz tone in Ogg Opus (16 kbit/s mono, a few KB), which
# `flaxative-media-playback`'s clip decoder tests also read.
ffmpeg -hide_banner -loglevel error -y -fflags +bitexact -flags:a +bitexact \
  -f lavfi -i sine=frequency=523:sample_rate=8000:duration=2 \
  -c:a pcm_s16le -ac 1 -map_metadata -1 \
  "$media/two_seconds.wav"
ffmpeg -hide_banner -loglevel error -y -fflags +bitexact -flags:a +bitexact \
  -f lavfi -i sine=frequency=440:sample_rate=48000:duration=2 \
  -c:a libopus -b:a 16k -ac 1 -application audio \
  "$media/two_seconds_opus.ogg"

ls -l "$media"
