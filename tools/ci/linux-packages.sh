#!/usr/bin/env bash
# The system packages of ci.yaml's Linux job (#1532), in one place for both ways of getting them:
#
#   - baked into the CI image (tools/ci/image/Dockerfile), which ci.yaml uses when the repository
#     variable FLUXER_CI_IMAGE names it: the job then installs nothing;
#   - installed by the job itself in a bare ubuntu:22.04 (no variable, or an image built from
#     another version of this file), as every run did before: about 4.5 minutes.
#
# The last line writes /etc/fluxer-ci-image: the sha256 of this file and the two versions below.
# ci.yaml compares it with the checked-out file, so an image built from an older version is
# topped up by running this script again rather than trusted.
#
# Needs CLANG_VERSION, CUDA_VERSION, CUDA_HOME, CXX and VK_ICD_FILENAMES (ci.yaml's job env;
# the Dockerfile sets the same values). apt's output goes to $BUILD_LOG (default /dev/null).
#
# What the packages are for: the -dev packages are what iced/wgpu/winit, rusqlite, keyring
# (D-Bus), audio and the offscreen screenshot tests (lavapipe via mesa-vulkan-drivers) need.
# `file` is for appimagetool, which the packaging test (xtask/tests/package.rs) runs with
# FLUXER_PACKAGE_TESTS=1. For the LiveKit SDK (webrtc-sys): libglib2.0-dev (its build script asks
# pkg-config for glib/gio), libva-dev (with libva's headers it compiles its VAAPI H264 encoder,
# which loads libva lazily at run time; spec §7.2, Screen share 18) and clang from apt.llvm.org,
# because 22.04's own clang is older than the libc++ inside the prebuilt libwebrtc accepts;
# `clang-21` depends on `libclang1-21`, the libclang that the `pipewire` crate's bindgen loads
# (Screen share 14, 30). The test binaries link libwebrtc statically; PipeWire and GLib
# dynamically, present on the runner through their -dev packages.
set -euo pipefail

: "${CLANG_VERSION:?}" "${CUDA_VERSION:?}" "${CUDA_HOME:?}" "${CXX:?}" "${VK_ICD_FILENAMES:?}"
BUILD_LOG=${BUILD_LOG:-/dev/null}
export DEBIAN_FRONTEND=noninteractive

# Ubuntu's archive stalled in runs 404 and 405 (it accepted connections and sent nothing), and
# the mirror used instead was out of step in runs 414 and 415 (404 for a package its own index
# listed). So: the archive when it really delivers its index within 20 s, else the mirror if that
# answers; downloads retried with a time limit.
echo 'Acquire::Retries "5"; Acquire::http::Timeout "20";' > /etc/apt/apt.conf.d/80-retries
apt_probe() { timeout 20 bash -c 'exec 3<>/dev/tcp/'"$1"'/80 && printf "GET /ubuntu/dists/jammy/InRelease HTTP/1.0\r\nHost: '"$1"'\r\n\r\n" >&3 && cat <&3 | grep -q "END PGP SIGNATURE"' 2>/dev/null; }
if ! apt_probe archive.ubuntu.com && apt_probe mirrors.mit.edu; then
  echo "apt: archive.ubuntu.com does not deliver; using mirrors.mit.edu"
  sed -i -E 's#http://(archive|security)\.ubuntu\.com/ubuntu/?#http://mirrors.mit.edu/ubuntu/#g' \
    /etc/apt/sources.list /etc/apt/sources.list.d/ubuntu.sources 2>/dev/null || true
fi
apt-get update -qq >>"$BUILD_LOG" 2>&1
# jq: xtask/tests/release_manifest.rs runs tools/release/manifest.jq and feed-swap.sh.
# dbus (dbus-daemon): flaxative-platform/tests/notify_session_bus.rs runs a private bus.
apt-get install -y -qq --no-install-recommends \
  ca-certificates build-essential pkg-config curl git file jq dbus \
  libssl-dev libdbus-1-dev libwayland-dev libxkbcommon-dev \
  libvulkan-dev mesa-vulkan-drivers libasound2-dev libpipewire-0.3-dev \
  libfontconfig1-dev libglib2.0-dev libva-dev >>"$BUILD_LOG" 2>&1
# webrtc-sys compiles its VAAPI H264 encoder only when pkg-config finds libva.
pkg-config --exists libva libva-drm || { echo "libva not found by pkg-config" | tee -a "$BUILD_LOG"; exit 1; }
curl -fsSL https://apt.llvm.org/llvm-snapshot.gpg.key -o /etc/apt/trusted.gpg.d/apt.llvm.org.asc
echo "deb https://apt.llvm.org/jammy/ llvm-toolchain-jammy-${CLANG_VERSION} main" > /etc/apt/sources.list.d/llvm.list
# The pipewire crate (0.8 to 0.10 alike) does not compile against 22.04's own PipeWire 0.3.48
# headers (spa_video_info_raw.flags, spa_meta_first, ...): take the 1.0 headers from the PipeWire
# upstream PPA. The binary still links libpipewire-0.3.so.0 and runs on 22.04's 0.3.48;
# release.yaml's linux-clean job checks that on a bare 22.04.
apt-get install -y -qq --no-install-recommends software-properties-common gnupg >>"$BUILD_LOG" 2>&1
# Launchpad is the flaky one (see below): its failures are retried, not fatal here.
for attempt in 1 2 3 4 5; do
  if add-apt-repository -y ppa:pipewire-debian/pipewire-upstream >>"$BUILD_LOG" 2>&1; then break; fi
  echo "apt: add-apt-repository attempt $attempt failed (Launchpad?); retrying in 30 s"
  sleep 30
done
apt-get update -qq >>"$BUILD_LOG" 2>&1 || true
# The PPA archive on Launchpad answers 503 for minutes at a time (runs 386 and 388 failed on it,
# and one earlier in the week): try for ten minutes before giving up.
ok=0
for attempt in 1 2 3 4 5 6 7 8 9 10; do
  if apt-get install -y -qq --no-install-recommends -o Acquire::Retries=3 "clang-${CLANG_VERSION}" libpipewire-0.3-dev >>"$BUILD_LOG" 2>&1; then ok=1; break; fi
  echo "apt: attempt $attempt failed (Launchpad PPA?); retrying in 60 s"
  sleep 60
  apt-get update -qq >>"$BUILD_LOG" 2>&1 || true
done
[ "$ok" = 1 ] || { echo "apt: clang/libpipewire could not be installed after 10 attempts"; exit 1; }
echo "libpipewire-0.3 headers $(pkg-config --modversion libpipewire-0.3)" | tee -a "$BUILD_LOG"
# NVENC: webrtc-sys compiles LiveKit's NVIDIA encoders only when $CUDA_HOME/include/cuda.h exists;
# libcuda and the NVENC library are dlopened at run time, so the binary still runs without an
# NVIDIA driver. cuda.h comes from NVIDIA's apt repository (cuda-cudart-dev, 26 MB installed; the
# toolkit itself is not needed).
curl -fsSL --retry 8 --retry-delay 5 --retry-all-errors --connect-timeout 20 https://developer.download.nvidia.com/compute/cuda/repos/ubuntu2204/x86_64/cuda-keyring_1.1-1_all.deb -o /tmp/cuda-keyring.deb
dpkg -i /tmp/cuda-keyring.deb >>"$BUILD_LOG" 2>&1
apt-get update -qq >>"$BUILD_LOG" 2>&1
apt-get install -y -qq --no-install-recommends "cuda-cudart-dev-${CUDA_VERSION}" >>"$BUILD_LOG" 2>&1
test -f "$CUDA_HOME/include/cuda.h" || { echo "cuda.h not found under $CUDA_HOME" | tee -a "$BUILD_LOG"; exit 1; }
echo "cuda.h: $CUDA_HOME/include/cuda.h" | tee -a "$BUILD_LOG"
{ git --version && curl --version | head -1 && "$CXX" --version | head -1; } | tee -a "$BUILD_LOG"
# Fail here, not in the screenshot tests, if the package stops shipping lavapipe.
test -f "$VK_ICD_FILENAMES" || { echo "lavapipe ICD not found: $VK_ICD_FILENAMES" | tee -a "$BUILD_LOG"; exit 1; }

echo "$(sha256sum "$0" | cut -d' ' -f1) clang=${CLANG_VERSION} cuda=${CUDA_VERSION}" > /etc/fluxer-ci-image
