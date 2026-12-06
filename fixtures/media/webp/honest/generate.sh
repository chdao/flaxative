#!/bin/bash
# The honest WebP corpus of the decoder tests (cosmetics re-check 3): libwebp's own
# bitstreams, through ffmpeg 8 (`libwebp` and `libwebp_anim`), small enough to commit.
#   tools: ffmpeg with libwebp; python3 for the muxed animation (`mux.py`, as `webpmux -frame`).
#   run:   fixtures/media/webp/honest/generate.sh   (rewrites the files next to it)
# After regenerating, record the published decoder's pixel digests again (`digests.txt`):
#   cargo run --offline --manifest-path tools/webp-published-digests/Cargo.toml -- \
#     fixtures/media/webp/honest > fixtures/media/webp/honest/digests.txt
set -eu
O=$(cd "$(dirname "$0")" && pwd)
f() { ffmpeg -nostdin -hide_banner -loglevel error -y "$@"; }
ALPHA="format=rgba,geq=r='r(X,Y)':g='g(X,Y)':b='b(X,Y)':a='255*X/W'"
for s in 64x64 128x128; do
  for src in testsrc2 noise; do
    if [ $src = testsrc2 ]; then IN="testsrc2=s=$s"; else IN="testsrc2=s=$s,noise=alls=100:allf=u"; fi
    f -f lavfi -i "$IN" -frames:v 1 -c:v libwebp -quality 50 "$O/${src}_${s}_q50.webp"
    f -f lavfi -i "$IN" -frames:v 1 -c:v libwebp -quality 90 "$O/${src}_${s}_q90.webp"
    f -f lavfi -i "$IN" -frames:v 1 -c:v libwebp -lossless 1 -quality 75 "$O/${src}_${s}_lossless.webp"
    f -f lavfi -i "$IN" -frames:v 1 -vf "$ALPHA" -pix_fmt yuva420p -c:v libwebp -quality 75 "$O/${src}_${s}_q75alpha.webp"
    f -f lavfi -i "$IN" -frames:v 1 -vf "$ALPHA" -pix_fmt bgra -c:v libwebp -lossless 1 -quality 75 "$O/${src}_${s}_losslessalpha.webp"
  done
done
# Banner-sized, and lossless at the most effort (many prefix-code groups).
f -f lavfi -i "testsrc2=s=640x128" -frames:v 1 -c:v libwebp -quality 90 "$O/testsrc2_640x128_q90.webp"
f -f lavfi -i "testsrc2=s=640x128" -frames:v 1 -vf "$ALPHA" -pix_fmt yuva420p -c:v libwebp -quality 75 "$O/testsrc2_640x128_q75alpha.webp"
f -f lavfi -i "testsrc2=s=640x128" -frames:v 1 -c:v libwebp -lossless 1 -quality 75 "$O/testsrc2_640x128_lossless.webp"
f -f lavfi -i "testsrc2=s=128x128,noise=alls=60:allf=u" -frames:v 1 -c:v libwebp -lossless 1 -quality 100 -compression_level 6 "$O/noise_128x128_lossless_m6.webp"
# q100 lossy with a lossless alpha plane (the shape of finding 2, small).
f -f lavfi -i "color=c=gray:s=256x256,noise=alls=100:allf=u" -frames:v 1 \
  -vf "format=rgba,geq=r='r(X,Y)':g='g(X,Y)':b='b(X,Y)':a='128+127*sin(X/50)*cos(Y/50)'" \
  -pix_fmt yuva420p -c:v libwebp -quality 100 "$O/noise_256x256_q100alpha.webp"
# Animations.
f -f lavfi -i "testsrc2=s=64x64:r=25" -frames:v 12 -c:v libwebp_anim -loop 0 -quality 60 "$O/anim12_64x64_lossy.webp"
f -f lavfi -i "testsrc2=s=64x64:r=25" -frames:v 12 -c:v libwebp_anim -loop 0 -lossless 1 "$O/anim12_64x64_lossless.webp"
f -f lavfi -i "testsrc2=s=64x64:r=25" -frames:v 12 -vf "$ALPHA" -pix_fmt yuva420p -c:v libwebp_anim -loop 0 -quality 60 "$O/anim12_64x64_lossyalpha.webp"
f -f lavfi -i "testsrc2=s=640x128:r=25" -frames:v 6 -c:v libwebp_anim -loop 0 -quality 60 "$O/anim6_640x128_lossy.webp"
# A 2-frame animation of libwebp still bitstreams (ALPH + VP8, then a small frame), as
# `webpmux -frame` builds it.
python3 -I "$O/mux.py" "$O/mux2_256x256_q100alpha.webp" 256 256 \
  "$O/noise_256x256_q100alpha.webp:0:0" "$O/testsrc2_64x64_q75alpha.webp:32:32"
