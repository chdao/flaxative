#!/usr/bin/env bash
# livekit-test-server.sh — run a local `livekit-server` in dev mode for the interop tests of
# `flaxative-voice` (crates/flaxative-voice/tests/livekit_interop.rs).
#
#   tools/livekit-test-server.sh          # download if needed, then run in the foreground
#   tools/livekit-test-server.sh --fetch  # download only, print the binary's path
#
# Then, in another shell:
#
#   FLUXER_LIVEKIT_TESTS=1 cargo test -p flaxative-voice --test livekit_interop -- --ignored
#
# `cargo xtask ci` with FLUXER_LIVEKIT_TESTS=1 (and `cargo xtask livekit-interop`) only uses
# `--fetch`: it starts the binary itself on free ports with a key pair of its own
# (xtask/src/livekit.rs, #1272), so gates running at once never share a server. Running this
# script by hand gives the shared dev server below, for the manual tests and spikes.
#
# The server is the version the instance runs (v1.12.0, k8s/30-livekit.yaml). Dev mode uses
# the well-known key pair `devkey` / `secret`, which the tests mint their tokens with. It
# listens on 127.0.0.1 only, on the server's default ports (signalling 7880, media 7881/tcp
# and 7882/udp). Nothing here needs a credential.
#
# The release archive is checked against the SHA-256 published with the release.
#
# Environment:
#   FLUXER_LIVEKIT_CACHE_DIR  where the binary is kept
#                             (default ${XDG_CACHE_HOME:-~/.cache}/fluxer-native/livekit-server)
#   LIVEKIT_SERVER_BIN        use this binary instead of downloading one
set -euo pipefail

version=1.12.0
cache=${FLUXER_LIVEKIT_CACHE_DIR:-${XDG_CACHE_HOME:-$HOME/.cache}/fluxer-native/livekit-server}

case "$(uname -s)-$(uname -m)" in
  Linux-x86_64)
    asset="livekit_${version}_linux_amd64.tar.gz"
    sha256=9b89eb169c6c5795393bad6b52a9d0c73640a5993b37162558b4e249e5fe3aee
    ;;
  Linux-aarch64)
    asset="livekit_${version}_linux_arm64.tar.gz"
    sha256=e72adb7d824b300ce54dde7c80c901d4062d1ca2f74b14d6fa56cbe32cc2b07a
    ;;
  *)
    echo "livekit-test-server.sh: no livekit-server release for $(uname -s) $(uname -m);" \
      "set LIVEKIT_SERVER_BIN" >&2
    asset=
    sha256=
    ;;
esac

fetch() {
  if [ -n "${LIVEKIT_SERVER_BIN:-}" ]; then
    echo "$LIVEKIT_SERVER_BIN"
    return
  fi
  local bin="$cache/$version/livekit-server"
  if [ ! -x "$bin" ]; then
    [ -n "$asset" ] || exit 1
    mkdir -p "$cache/$version"
    local archive="$cache/$version/$asset"
    curl -fsSL --retry 3 -o "$archive" \
      "https://github.com/livekit/livekit/releases/download/v${version}/${asset}"
    echo "$sha256  $archive" | sha256sum -c - >/dev/null
    tar -xzf "$archive" -C "$cache/$version" livekit-server
    rm -f "$archive"
    chmod +x "$bin"
  fi
  echo "$bin"
}

bin=$(fetch)
if [ "${1-}" = "--fetch" ]; then
  echo "$bin"
  exit 0
fi

# Loopback only (`--bind` for signalling, `--node-ip` for the ICE candidates), so the tests
# never depend on, or expose anything to, the network the machine is on.
exec "$bin" --dev --bind 127.0.0.1 --node-ip 127.0.0.1
